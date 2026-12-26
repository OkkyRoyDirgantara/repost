use engine_http::proxy::{PacEvaluator, Proxy, ProxyRoute, resolve_pac};
use engine_http::tls::TlsSettings;
use engine_http::url::{Target, Url};
use engine_http::{Auth, ErrorKind, Request, Stage};
use testkit::Server;
use testkit::certs::{Certs, accept};
use testkit::proxy::TestProxy;
use testkit::recorder::{Recorder, Script};

use crate::{body, completed, engine, failed, folder, send};

struct World {
    http: Recorder,
    https: Server,
    seen: Script,
    tls: std::sync::Arc<TlsSettings>,
    certs: Certs,
}

async fn world(name: &str) -> World {
    let certs = Certs::new(&folder(name));
    let context = certs.server_context(false, |_| {});
    let seen = Script::default();
    let shared = seen.clone();
    let https = Server::start(move |stream| {
        let (context, script) = (context.clone(), shared.clone());
        async move {
            if let Ok(tls) = accept(&context, stream).await {
                script.serve(tls).await;
            }
        }
    })
    .await;
    let tls = std::sync::Arc::new(TlsSettings {
        system_roots: false,
        extra_ca: vec![certs.path("ca.pem")],
        ..TlsSettings::default()
    });
    World {
        http: Recorder::start().await,
        https,
        seen,
        tls,
        certs,
    }
}

#[tokio::test]
async fn all_kinds_with_login() {
    let world = world("proxy-certs").await;
    let plain = TestProxy::start(Some("us er:p@ss"), None).await;
    let context = world.certs.server_context(false, |_| {});
    let secure = TestProxy::start(Some("us er:p@ss"), Some(context)).await;
    let engine = engine();
    for (scheme, proxy) in [
        ("http", &plain),
        ("https", &secure),
        ("socks4", &plain),
        ("socks4a", &plain),
        ("socks5", &plain),
        ("socks5h", &plain),
    ] {
        let address = format!("{scheme}://us%20er:p%40ss@{}", proxy.server.addr);
        for https in [false, true] {
            let port = if https {
                world.https.addr.port()
            } else {
                world.http.server.addr.port()
            };
            // The name shows who resolves it.
            let url = format!(
                "{}://localhost:{port}/p",
                if https { "https" } else { "http" }
            );
            let mut request = Request::new("GET", &url);
            request.settings.tls = world.tls.clone();
            request.settings.proxy = ProxyRoute::via(Proxy::parse(&address).expect("proxy"));
            request.authorize(&Auth::Bearer("secret-token".into()));
            let (summary, _) = send(&engine, &request).await;
            completed(&summary);
            assert_eq!(body(&summary), "ok");
            let log = proxy.log.take().join("\n");
            match scheme {
                "http" | "https" if https => {
                    assert!(log.starts_with(&format!("CONNECT localhost:{port} HTTP/1.1\r\n")));
                    assert!(!log.contains("secret-token"), "{log}");
                }
                "http" | "https" => assert!(log.starts_with(&format!("GET {url} HTTP/1.1\r\n"))),
                "socks4" | "socks5" => assert!(log.contains(" 127.0.0.1:"), "{log}"),
                _ => assert!(log.contains(" localhost:"), "{log}"),
            }
            let seen = if https {
                &world.seen
            } else {
                &world.http.script
            };
            assert_eq!(seen.take().len(), 1);
        }
        // The target is closed. The proxy is to be blamed, not the network of the user.
        let mut request = Request::new("GET", "https://127.0.0.1:1/");
        request.settings.proxy = ProxyRoute::via(Proxy::parse(&address).expect("proxy"));
        request.settings.tls = world.tls.clone();
        let (summary, _) = send(&engine, &request).await;
        let err = failed(&summary);
        assert_eq!(
            (err.stage, err.kind),
            (Stage::ProxyHandshake, ErrorKind::ProxyRefused),
            "{scheme} {err}"
        );
        // Wrong login.
        let address = address.replace("us%20er:p%40ss", "wrong:x");
        let mut request = Request::new("GET", &world.https.https("/"));
        request.settings.tls = world.tls.clone();
        request.settings.proxy = ProxyRoute::via(Proxy::parse(&address).expect("proxy"));
        let (summary, _) = send(&engine, &request).await;
        let err = failed(&summary);
        assert_eq!(
            (err.stage, err.kind),
            (Stage::ProxyHandshake, ErrorKind::ProxyLogin),
            "{scheme} {err}"
        );
        proxy.log.take();
    }
}

/// An HTTP proxy that forwards answers 407 like a normal response.
#[tokio::test]
async fn forwarded_407_is_a_response() {
    let world = world("proxy-certs-2").await;
    let proxy = TestProxy::start(Some("a:b"), None).await;
    let mut request = Request::new("GET", &world.http.server.url("/"));
    request.settings.proxy =
        ProxyRoute::via(Proxy::parse(&proxy.server.addr.to_string()).expect("proxy"));
    let (summary, _) = send(&engine(), &request).await;
    completed(&summary);
    let head = summary.exchanges[0].response.as_ref().expect("head");
    assert_eq!(head.status, 407);
}

struct Double(String);

impl PacEvaluator for Double {
    async fn find_proxy(&self, _: &str, _: &str) -> Result<String, String> {
        Ok(self.0.clone())
    }
}

/// `HTTPS` and `SOCKS5` in a PAC answer are used, and the next entry is used when a proxy
/// can't be reached.
#[tokio::test]
async fn pac_results_are_used() {
    let world = world("proxy-certs-3").await;
    let plain = TestProxy::start(None, None).await;
    let context = world.certs.server_context(false, |_| {});
    let secure = TestProxy::start(None, Some(context)).await;
    let engine = engine();
    let url = world.https.https("/");
    let target = Target::new(&Url::parse(&url), true).expect("target");
    let (s, p) = (secure.server.addr, plain.server.addr);
    for (answer, wanted, warnings) in [
        (format!("HTTPS {s}"), "CONNECT", 0),
        (format!("SOCKS5 {p}; DIRECT"), "socks5", 0),
        (
            format!("PROXY 127.0.0.1:1; SOCKS5 {p}; DIRECT"),
            "socks5",
            1,
        ),
    ] {
        let mut request = Request::new("GET", &url);
        request.settings.tls = world.tls.clone();
        let route = resolve_pac(&Double(answer.clone()), &target).await;
        request.settings.proxy = route.expect("route");
        // A new engine, so that no connection is reused.
        let (summary, _) = send(&crate::engine(), &request).await;
        completed(&summary);
        let log = [secure.log.take(), plain.log.take()].concat().join("\n");
        assert!(log.starts_with(wanted), "{answer}: {log}");
        assert_eq!(summary.exchanges[0].warnings.len(), warnings);
        world.seen.take();
    }
    // An unknown word stops the request.
    let err = resolve_pac(&Double("QUIC x:1; DIRECT".into()), &target).await;
    assert_eq!(err.expect_err("error").kind, ErrorKind::ProxyUnresolved);
    // An unreachable proxy without another entry is an error, not a direct connection.
    let mut request = Request::new("GET", &url);
    request.settings.tls = world.tls.clone();
    let route = resolve_pac(&Double("SOCKS5 127.0.0.1:1".into()), &target).await;
    request.settings.proxy = route.expect("route");
    let (summary, _) = send(&engine, &request).await;
    assert_eq!(failed(&summary).stage, Stage::Connect);
    assert_eq!(world.seen.count(), 0);
}
