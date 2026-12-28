//! Files that find the proxy of an address, in the locked process.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use api_engine::http::engine::Summary;
use api_engine::http::proxy::ProxyChoice;
use api_engine::http::system_proxy::proxy_watch::{
    ProxyConfig, ProxyConfigSource, ProxyEnv, SourceRecord, Url,
};
use api_engine::http::{Engine, Hold, Outcome, Request, Stage};
use api_engine::{SystemProxy, http};
use api_scripts::pac::{Pac, PacQuestion};
use api_testkit::proxy::TestProxy;
use api_testkit::recorder::{Recorder, Reply};
use tokio_util::sync::CancellationToken;

fn program() -> PathBuf {
    env!("CARGO_BIN_EXE_script-host").into()
}

fn pac() -> Pac {
    Pac::new(Some(program()))
}

const QUESTION: PacQuestion<'static> = PacQuestion {
    url: "https://api.corp.test:8443/",
    host: "api.corp.test",
    own: Ipv4Addr::new(10, 1, 2, 3),
};

/// The names of a small company.
async fn lookup(name: String) -> Vec<IpAddr> {
    match name.as_str() {
        "api.corp.test" => vec!["fe80::1".parse().unwrap(), "10.20.30.40".parse().unwrap()],
        "only-v6.test" => vec!["fe80::1".parse().unwrap()],
        _ => Vec::new(),
    }
}

async fn run(pac: &Pac, body: &str) -> Result<String, String> {
    let script = format!("function FindProxyForURL(url, host) {{ {body} }}");
    ask(pac, &script).await
}

async fn ask(pac: &Pac, script: &str) -> Result<String, String> {
    let answer = pac.find(&Arc::from(script), QUESTION, lookup).await;
    answer.map_err(|error| error.0)
}

#[tokio::test]
async fn a_file_of_a_company() {
    let pac = pac();
    let script = r#"
        var inside = "PROXY proxy.corp.test:3128; DIRECT";
        function FindProxyForURL(url, host) {
          if (isPlainHostName(host) || dnsDomainIs(host, ".local")) return "DIRECT";
          if (shExpMatch(url, "https://*:8443/") && isInNet(host, "10.20.0.0", "255.255.0.0"))
            return inside;
          return "SOCKS5 s:1";
        }"#;
    let answer = ask(&pac, script).await;
    assert_eq!(answer.unwrap(), "PROXY proxy.corp.test:3128; DIRECT");
    assert!(pac.is_running().await);
    // The same process answers the next question.
    let start = Instant::now();
    ask(&pac, script).await.unwrap();
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[tokio::test]
async fn the_functions_of_the_format() {
    let pac = pac();
    for (expression, want) in [
        ("isPlainHostName('www')", "true"),
        ("isPlainHostName('www.a')", "false"),
        ("isPlainHostName('::1')", "false"),
        ("dnsDomainIs('www.a.test', '.a.test')", "true"),
        ("dnsDomainIs('www', '.a.test')", "false"),
        ("localHostOrDomainIs('www', 'www.a.test')", "true"),
        ("localHostOrDomainIs('www.a.test', 'www.a.test')", "true"),
        ("localHostOrDomainIs('www.b.test', 'www.a.test')", "false"),
        ("isResolvable('api.corp.test')", "true"),
        ("isResolvable('nobody.test')", "false"),
        ("dnsResolve('API.corp.test')", "10.20.30.40"),
        ("dnsResolve('only-v6.test')", "null"),
        ("dnsResolve('1.2.3.4')", "1.2.3.4"),
        ("isInNet('10.20.99.1', '10.20.0.0', '255.255.0.0')", "true"),
        (
            "isInNet('192.168.1.1', '192.168.1.0', '255.255.255.0')",
            "true",
        ),
        (
            "isInNet('192.168.2.1', '192.168.1.0', '255.255.255.0')",
            "false",
        ),
        ("isInNet('nobody.test', '0.0.0.0', '0.0.0.0')", "false"),
        ("convert_addr('104.16.41.2')", "1745889538"),
        ("convert_addr('255.0.0.1')", "-16777215"),
        ("myIpAddress()", "10.1.2.3"),
        ("dnsDomainLevels('www')", "0"),
        ("dnsDomainLevels('www.a.test')", "2"),
        ("shExpMatch('http://a.test/x/y', '*/x/*')", "true"),
        ("shExpMatch('a-test', 'a.test')", "false"),
        ("shExpMatch('a1', 'a?')", "true"),
        ("shExpMatch('b.test', '(a.test|b.test)')", "true"),
        ("shExpMatch('bb.test', 'a.test|b.test')", "false"),
        ("alert('x')", "undefined"),
        ("weekdayRange('SUN', 'SAT', 'GMT')", "true"),
        ("weekdayRange('XXX')", "false"),
        ("timeRange(0, 23)", "true"),
        ("timeRange(0, 0, 23, 59)", "true"),
        ("timeRange(0, 0, 0, 23, 59, 59, 'GMT')", "true"),
        ("dateRange(1, 31)", "true"),
        ("dateRange('JAN', 'DEC', 'GMT')", "true"),
        ("dateRange(1, 'JAN', 2000, 31, 'DEC', 2999)", "true"),
        ("dateRange(1, 'JAN', 2000, 31, 'DEC', 2001)", "false"),
        ("dateRange(1995)", "false"),
        ("dateRange(1, 'JAN', 'FEB', 2)", "false"),
        ("dateRange()", "false"),
        ("typeof FindProxyForURLEx", "undefined"),
    ] {
        let got = run(&pac, &format!("return String({expression})")).await;
        assert_eq!(got.as_deref(), Ok(want), "{expression}");
    }
}

/// The clock stands still for these, in the zone of UTC.
#[tokio::test]
async fn ranges_of_time() {
    let pac = pac();
    // Friday, 25 December 2026, 17:30:10.
    let clock = "const at = Date.UTC(2026, 11, 25, 17, 30, 10); \
        const Real = Date; Date = function () { return new Real(at); };";
    for (expression, want) in [
        ("weekdayRange('FRI', 'GMT')", true),
        ("weekdayRange('MON', 'FRI', 'GMT')", true),
        ("weekdayRange('FRI', 'MON', 'GMT')", true),
        ("weekdayRange('SAT', 'THU', 'GMT')", false),
        ("timeRange(17, 'GMT')", true),
        ("timeRange(18, 'GMT')", false),
        ("timeRange(9, 17, 'GMT')", true),
        ("timeRange(22, 6, 'GMT')", false),
        ("timeRange(16, 6, 'GMT')", true),
        ("timeRange(9, 0, 17, 30, 'GMT')", true),
        ("timeRange(9, 0, 17, 29, 'GMT')", false),
        ("timeRange(17, 30, 0, 17, 30, 10, 'GMT')", true),
        ("timeRange(17, 30, 0, 17, 30, 9, 'GMT')", false),
        ("timeRange('x', 'GMT')", false),
        ("dateRange(25, 'GMT')", true),
        ("dateRange(20, 24, 'GMT')", false),
        ("dateRange('DEC', 'GMT')", true),
        ("dateRange('NOV', 'FEB', 'GMT')", true),
        ("dateRange(2026, 'GMT')", true),
        ("dateRange(24, 'DEC', 26, 'DEC', 'GMT')", true),
        ("dateRange(26, 'DEC', 24, 'DEC', 'GMT')", false),
        ("dateRange('JAN', 2025, 'NOV', 2026, 'GMT')", false),
        ("dateRange(24, 'DEC', 2025, 26, 'DEC', 2026, 'GMT')", true),
    ] {
        let got = run(&pac, &format!("{clock} return String({expression})")).await;
        assert_eq!(got, Ok(want.to_string()), "{expression}");
    }
}

#[tokio::test]
async fn only_names_that_are_needed_are_looked_up() {
    let pac = pac();
    let asked = Mutex::new(Vec::new());
    // The script catches the error and would go on with a wrong answer.
    let script = "function FindProxyForURL(url, host) {
        let ip; try { ip = dnsResolve('A.test'); } catch { return 'DIRECT'; }
        return ip ? 'PROXY ' + ip : isResolvable('b.test') ? 'PROXY b' : 'PROXY c:1'; }";
    let look = |name: String| {
        asked.lock().unwrap().push(name);
        async { Vec::new() }
    };
    let answer = pac.find(&Arc::from(script), QUESTION, look).await;
    assert_eq!(answer.unwrap(), "PROXY c:1");
    assert_eq!(*asked.lock().unwrap(), ["a.test", "b.test"]);
}

#[tokio::test]
async fn what_can_go_wrong() {
    let pac = pac();
    for (script, want) in [
        ("", "the function FindProxyForURL is missing"),
        ("function (", "function name expected"),
        (
            "function FindProxyForURL() { return x; }",
            "x is not defined",
        ),
        (
            "function FindProxyForURL() {}",
            "FindProxyForURL did not return a text",
        ),
        (
            "function FindProxyForURL() { return fetch('http://a.test'); }",
            "fetch",
        ),
        (
            "function FindProxyForURL() { for (let i = 0; ; i++) dnsResolve('n' + i); }",
            "It looks up more than 20 names",
        ),
        (
            "function FindProxyForURL() { const a = []; for (;;) a.push('x'.repeat(1e6) + a.length); }",
            "It needs too much memory",
        ),
        (
            "function FindProxyForURL() { return 'x'.repeat(1e6); }",
            "The process for the file stopped",
        ),
    ] {
        let error = ask(&pac, script).await.unwrap_err();
        assert!(error.contains(want), "{script}: {error}");
    }
    // The next file has a new process.
    assert_eq!(run(&pac, "return 'DIRECT'").await.unwrap(), "DIRECT");
}

#[tokio::test]
async fn a_file_without_an_end_is_stopped() {
    let start = Instant::now();
    let error = run(&pac(), "for (;;) {}").await.unwrap_err();
    assert_eq!(error, "It did not come to an end in time");
    assert!(start.elapsed() < Duration::from_secs(10));
}

/// The question of a request that was cancelled.
#[tokio::test]
async fn a_question_can_be_given_up() {
    let pac = pac();
    let script: Arc<str> =
        "function FindProxyForURL(url, host) { return dnsResolve(host); }".into();
    let never = |_| std::future::pending::<Vec<IpAddr>>();
    let question = pac.find(&script, QUESTION, never);
    let given_up = tokio::time::timeout(Duration::from_secs(1), question).await;
    assert!(given_up.is_err());
    assert!(!pac.is_running().await);
    let answer = pac.find(&script, QUESTION, lookup).await;
    assert_eq!(answer.unwrap(), "10.20.30.40");
}

/// An engine on a computer whose system names this PAC file.
fn engine(file: &str) -> Engine {
    let url = Url::parse(file).unwrap();
    let source = ProxyConfigSource::SystemConfigurationState;
    let config = ProxyConfig::from_records(vec![SourceRecord::pac(source, url)]);
    let env = ProxyEnv::from_vars([("a", "b")]).unwrap();
    let system = SystemProxy::fixed(config, env, Some(program()));
    Engine::with(std::env::temp_dir(), Hold::default(), system)
}

async fn get(engine: &Engine, url: &str) -> Summary {
    let mut request = Request::new("GET", url);
    request.settings.keep_alive = false;
    request.settings.proxy = ProxyChoice::System {
        use_environment: false,
    };
    let (out, _) = tokio::sync::mpsc::channel(1);
    engine.send(&request, &out, &CancellationToken::new()).await
}

fn error(summary: &Summary) -> &http::EngineError {
    match &summary.outcome {
        Outcome::Failed(error) => error,
        other => panic!("{other:?}"),
    }
}

/// The whole way: the system names a file, a server gives it, it is run, and the proxy that it
/// names is used.
#[tokio::test]
async fn a_request_goes_the_way_of_the_file() {
    let (files, target) = (Recorder::start().await, Recorder::start().await);
    let proxy = TestProxy::start(None, None).await;
    let (address, port) = (proxy.server.addr, target.server.addr.port());
    let script = format!(
        "function FindProxyForURL(url, host) {{
            if (url.includes('secret') || url.includes('user')) return 'PROXY leak:1';
            return shExpMatch(host, '*.shop.test') ? 'SOCKS5 {address}' : 'PROXY {address}'; }}"
    );
    files
        .script
        .replies([Reply::new(200, &[], script.as_bytes())]);
    let engine = engine(&files.server.url("/proxy.pac"));

    let first = get(
        &engine,
        &format!("http://user:secret@api.shop.test:{port}/a?secret=1"),
    )
    .await;
    assert!(matches!(first.outcome, Outcome::Completed), "{first:?}");
    assert_eq!(
        proxy.log.take(),
        [format!("socks5 api.shop.test:{port} type=3")]
    );
    assert!(first.exchanges[0].timings.proxy > Duration::from_millis(1));

    // The redirect leads to a host with another proxy.
    let next = format!("http://news.test:{port}/b");
    let redirect = Reply::new(302, &[("Location", next.as_str())], b"");
    target.script.replies([redirect]);
    let second = get(&engine, &format!("http://api.shop.test:{port}/a")).await;
    assert!(matches!(second.outcome, Outcome::Completed), "{second:?}");
    let log = proxy.log.take();
    assert!(log[0].starts_with("socks5 api.shop.test"), "{log:?}");
    assert!(
        log[1].starts_with(&format!("GET {next} HTTP/1.1")),
        "{log:?}"
    );

    // What runs on this computer needs no proxy, and the file was loaded once.
    get(&engine, &target.server.url("/own")).await;
    assert!(proxy.log.take().is_empty());
    let loads = files.script.take();
    assert_eq!(loads.len(), 1);
    assert!(loads[0].head_text().starts_with("GET /proxy.pac HTTP/1.1"));
}

#[tokio::test]
async fn without_an_answer_nothing_is_sent() {
    let (files, target) = (Recorder::start().await, Recorder::start().await);
    let port = target.server.addr.port();
    // Looked up directly this host is unknown, so a request without the proxy would fail in DNS.
    let url = format!("http://api.shop.test:{port}/");
    let broken = "function FindProxyForURL() { throw new Error('no idea'); }";
    for (reply, text) in [
        (Reply::new(404, &[], b"gone"), "can't be loaded"),
        (Reply::new(200, &[], &[b' '; 1_100_000]), "can't be loaded"),
        (Reply::new(200, &[], b"<html>"), "gave no proxy"),
        (
            Reply::new(200, &[], broken.as_bytes()),
            "gave no proxy: no idea",
        ),
    ] {
        files.script.replies([reply]);
        let summary = get(&engine(&files.server.url("/p")), &url).await;
        let error = error(&summary);
        assert_eq!(error.stage, Stage::ProxyLookup);
        assert!(error.message.contains(text), "{error}");
    }
    let summary = get(&engine("http://127.0.0.1:1/p"), &url).await;
    assert!(error(&summary).detail.contains("Connection refused"));
    assert_eq!(target.script.count(), 0);
}

#[tokio::test]
async fn the_file_can_lie_on_this_computer() {
    let path = std::env::temp_dir().join(format!("pac {}.js", api_scripts::uuid()));
    std::fs::write(
        &path,
        "function FindProxyForURL() { return 'PROXY 127.0.0.1:1'; }",
    )
    .unwrap();
    let url = Url::from_file_path(&path).unwrap();
    let summary = get(&engine(url.as_str()), "http://api.shop.test/").await;
    std::fs::remove_file(&path).unwrap();
    assert!(
        error(&summary)
            .message
            .contains("Can't reach the proxy 127.0.0.1:1")
    );
}
