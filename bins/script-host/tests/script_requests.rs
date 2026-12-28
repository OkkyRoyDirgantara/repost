//! `pm.sendRequest` and the cookies that scripts may use.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_scripts::Phase::{PostResponse, PreRequest};
use api_scripts::{Answer, ResponseBody, ScriptCookie};
use script_common::backend::TestBackend;
use script_common::client::body_prefix;
use script_common::server::EchoServer;
use script_common::{Bench, Outcome, response};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

fn cookie(domain: &str, name: &str, value: &str) -> ScriptCookie {
    ScriptCookie {
        name: name.into(),
        value: value.into(),
        domain: domain.into(),
        path: "/".into(),
        ..ScriptCookie::default()
    }
}

/// A script in which `URL` stands for the server under the name `main.test`, and `OTHER` for the
/// same server under a name that scripts have no right to.
async fn run(bench: &Bench, server: &EchoServer, code: &str) -> Outcome {
    let code = code
        .replace("URL", &format!("http://main.test:{}", server.port()))
        .replace("OTHER", &format!("http://other.test:{}", server.port()));
    bench.pre(&code).await
}

fn stored(bench: &Bench) -> Vec<String> {
    let jar = bench.backend.jar.lock().unwrap();
    let mut list: Vec<String> = jar
        .0
        .iter()
        .map(|c| format!("{} {}={}", c.domain, c.name, c.value))
        .collect();
    list.sort();
    list
}

#[tokio::test(flavor = "multi_thread")]
async fn responses_arrive_in_a_callback_or_a_promise() {
    let (bench, server) = (Bench::new(), EchoServer::start());
    let code = "
        pm.sendRequest('URL/callback?status=201', (error, r) => {
            console.log(error, r.code, r.status, r.headers.get('content-type'), r.json().text, r.responseSize > 50, r.responseTime >= 0);
        });
        const r = await pm.sendRequest({ url: 'URL/promise', method: 'POST', header: { 'X-Own': '{{x}}' }, body: { mode: 'raw', raw: 'héllo' } });
        console.log(r.json().method, r.json().body, r.text() === JSON.stringify(r.json()));";
    let outcome = run(&bench, &server, code).await.fine();
    let mut logs = outcome.logs();
    logs.sort_by_key(|log| !log.starts_with("null"));
    assert_eq!(
        logs,
        [
            "null 201 Created application/json; charset=utf-8 héllo 日本 ✓ true true",
            "POST héllo true"
        ]
    );
    let sent = server.take_log();
    let promise = sent
        .iter()
        .find(|request| request["url"] == "/promise")
        .unwrap();
    assert_eq!((sent.len(), &promise["body"]), (2, &"héllo".into()));
    // As in Postman, variables are not filled in.
    assert!(
        promise["headers"]
            .to_string()
            .contains(r#"["X-Own","{{x}}"]"#)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_requests_give_an_error() {
    let (bench, server) = (Bench::new(), EchoServer::start());
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let code = "
        pm.sendRequest('http://CLOSED/', (e, r) => console.log(e.name, e.message, e.code, r));
        try { await pm.sendRequest('http://nowhere.invalid/'); } catch (e) { console.log(e.code, e.message); }
        try { await pm.sendRequest('http://CLOSED/lost'); } catch (e) { throw e; }";
    let outcome = run(
        &bench,
        &server,
        &code.replace("CLOSED", &closed.to_string()),
    )
    .await;
    let refused = format!("connect ECONNREFUSED {closed}");
    let mut logs = outcome.logs();
    logs.sort();
    assert_eq!(
        logs,
        [
            "ENOTFOUND getaddrinfo ENOTFOUND nowhere.invalid".to_owned(),
            format!("Error {refused} ECONNREFUSED undefined")
        ]
    );
    assert_eq!(outcome.error(), format!("Error: {refused}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_start_in_the_order_of_the_script_ten_at_a_time() {
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let mut bench = Bench::new();
    let counts = (now.clone(), most.clone());
    bench.backend = Arc::new(TestBackend {
        answers: Some(Arc::new(move |request| {
            let (now, most) = counts.clone();
            most.fetch_max(now.fetch_add(1, Relaxed) + 1, Relaxed);
            // The later ones are the faster ones.
            let number: u64 = request["url"]["path"][0].as_str().unwrap().parse().unwrap();
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(30 - number % 10 * 3)).await;
                now.fetch_sub(1, Relaxed);
                Ok(response(ResponseBody::Memory(number.to_string().into())))
            })
        })),
        ..TestBackend::default()
    });
    let code = "
        const done = [];
        for (let i = 0; i < 45; i++) pm.sendRequest('http://x.test/' + i, (e, r) => { done.push(r.json()); if (done.length === 45) console.log(done); });";
    let outcome = bench.pre(code).await.fine();
    let started: Vec<String> = bench
        .backend
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r["url"]["path"].to_string())
        .collect();
    let want: Vec<String> = (0..45).map(|i| format!("[\"{i}\"]")).collect();
    assert_eq!(started, want);
    assert_eq!(most.load(Relaxed), 10);
    let mut done: Vec<u32> = serde_json::from_str(&outcome.logs()[0]).unwrap();
    assert_ne!(done, (0..45).collect::<Vec<_>>());
    done.sort_unstable();
    assert_eq!(done, (0..45).collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_dropped_with_a_warning() {
    let (bench, server) = (Bench::new(), EchoServer::start());
    let code = "
        const formdata = [{ key: 'text', value: 'v', type: 'text' }, { key: 'file', type: 'file', src: '/etc/passwd' }];
        await pm.sendRequest({ url: 'URL/form', method: 'POST', body: { mode: 'formdata', formdata } });
        await pm.sendRequest({ url: 'URL/file', method: 'POST', body: { mode: 'file', file: { src: '/etc/passwd' } } });
        await pm.sendRequest({ url: 'URL/text', method: 'POST', body: { mode: 'raw', raw: '/etc/passwd' } });";
    let outcome = run(&bench, &server, code).await.fine();
    assert_eq!(
        outcome.warnings(),
        ["uploading files from scripts is not allowed"; 2]
    );
    let asked = bench.backend.requests.lock().unwrap().clone();
    assert_eq!(asked[0]["body"]["formdata"].as_array().unwrap().len(), 1);
    assert!(!asked[0].to_string().contains("passwd") && !asked[1].to_string().contains("passwd"));
    assert_eq!(asked[2]["body"]["raw"], "/etc/passwd");
}

#[tokio::test(flavor = "multi_thread")]
async fn large_responses() {
    let (bench, server) = (Bench::new(), EchoServer::start());
    let code = "
        const r = await pm.sendRequest('URL/?size=30000000');
        console.log(r.responseSize, r.stream.length, r.text().length);
        pm.sendRequest('URL/?size=60000000', (e) => console.log(e.message));";
    let outcome = run(&bench, &server, code).await.fine();
    assert_eq!(
        outcome.logs(),
        [
            "30000000 30000000 30000000",
            "the response is above the limit of 50 MB for scripts"
        ]
    );
    // The files with these bodies are gone.
    let mut files = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
    let own = |name: String| name.starts_with(&body_prefix());
    assert!(!files.any(|file| own(file.file_name().to_string_lossy().into_owned())));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_response_that_nobody_waits_for() {
    // The script is over when its callbacks are: Postman waits for every request.
    let (bench, server) = (Bench::new(), EchoServer::start());
    let outcome = run(
        &bench,
        &server,
        "pm.sendRequest('URL/?delay=100'); console.log('end');",
    )
    .await
    .fine();
    assert_eq!(outcome.logs(), ["end"]);
    assert_eq!(server.take_log().len(), 1);
    assert!(outcome.time >= Duration::from_millis(100));
}

#[tokio::test(flavor = "multi_thread")]
async fn cookies_of_an_allowed_host() {
    let (bench, server) = (Bench::new(), EchoServer::start());
    bench
        .backend
        .jar
        .lock()
        .unwrap()
        .put(cookie("main.test", "old", "1"));
    let code = "
        const jar = pm.cookies.jar(), call = (name, ...args) => new Promise((go) => jar[name](...args, (e, v) => go(e ? 'error ' + e.message : v)));
        console.log((await call('getAll', 'URL/')).map((c) => c.name + '=' + c.value));
        const set = await call('set', 'URL/', { name: 'new', value: 'x', path: '/', httpOnly: true, expires: new Date(4e12) });
        console.log(set.name, set.httpOnly, await call('get', 'URL/', 'new'));
        await call('set', 'URL/', 'plain', 'y');
        await call('unset', 'URL/', 'old');
        pm.sendRequest('URL/cookie', (e, r, { cookies }) => {
            console.log(cookies.map((c) => c.name).sort(), cookies.get('session'), r.headers.has('Set-Cookie'));
            jar.unset('URL/', 'theme', () => {});
        });";
    let outcome = run(&bench, &server, code).await.fine();
    assert_eq!(
        outcome.logs(),
        [
            r#"["old=1"]"#,
            "new true x",
            r#"["new", "plain", "session", "theme"] abc123 true"#
        ]
    );
    assert_eq!(
        stored(&bench),
        [
            "main.test new=x",
            "main.test plain=y",
            "main.test session=abc123"
        ]
    );
    // The request took the cookies of the jar.
    assert!(
        server.take_log()[0]["headers"]
            .to_string()
            .contains(r#"["Cookie","new=x; plain=y"]"#)
    );
    let jar = bench.backend.jar.lock().unwrap();
    let new = jar.0.iter().find(|c| c.name == "new").unwrap();
    assert_eq!(
        (new.http_only, new.expires_at),
        (true, Some(4_000_000_000_000))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn cookies_of_other_hosts_stay_out_of_reach() {
    let (bench, server) = (Bench::new(), EchoServer::start());
    bench
        .backend
        .jar
        .lock()
        .unwrap()
        .put(cookie("other.test", "secret", "s3cret"));
    let code = "
        const jar = pm.cookies.jar(), call = (name, ...args) => new Promise((go) => jar[name](...args, (e, v) => go(e ? 'error ' + e.message : v)));
        for (const args of [['get', 'OTHER/', 'secret'], ['getAll', 'OTHER/'], ['set', 'OTHER/', 'secret', 'mine'], ['unset', 'OTHER/', 'secret'], ['clear', 'OTHER/']])
            console.log(args[0], await call(...args));
        await call('set', 'URL/', { name: 'wide', value: '1', domain: 'test' }).then((v) => console.log('wide', v));
        const show = (e, r, { cookies }) => console.log(r.code, r.headers.has('Set-Cookie'), cookies.count());
        pm.sendRequest('OTHER/cookie', show);
        pm.sendRequest('URL/?status=302&to=OTHER/cookie', show);";
    let outcome = run(&bench, &server, code).await.fine();
    let denied = "error CookieStore: programmatic access to \"other.test\" is denied";
    let mut want: Vec<String> = ["get", "getAll", "set", "unset", "clear"]
        .iter()
        .map(|name| format!("{name} {denied}"))
        .collect();
    want.push("wide error CookieStore: programmatic access to \"test\" is denied".into());
    want.push("200 false 0".into());
    want.push("200 false 0".into());
    assert_eq!(outcome.logs(), want);
    assert!(!format!("{:?}", outcome.logs()).contains("s3cret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pm_cookies_after_the_response() {
    let mut bench = Bench::new();
    bench
        .backend
        .jar
        .lock()
        .unwrap()
        .put(cookie("main.test", "session", "abc"));
    bench
        .backend
        .jar
        .lock()
        .unwrap()
        .put(cookie("other.test", "session", "s3cret"));
    let code = "console.log(pm.cookies.get('session'), pm.cookies.toObject(), pm.response.headers.has('Set-Cookie'), pm.request.headers.get('Cookie'));";
    bench.sent.headers = vec![api_scripts::SentHeader {
        name: "Cookie".into(),
        value: "session=abc".into(),
        is_own: false,
    }];
    let answer = |url: &str| {
        let mut response = response(ResponseBody::Memory("{}".into()));
        response
            .headers
            .push(("Set-Cookie".into(), "session=abc".into()));
        response.url = url.into();
        Answer::Response(response)
    };
    let outcome = bench
        .send(&[(PostResponse, code)], answer("http://main.test/a"))
        .await
        .fine();
    assert_eq!(outcome.logs(), [r#"abc {session: "abc"} true session=abc"#]);
    assert!(outcome.notices().is_empty());
    // A script made the request go to another host. It learns nothing about its cookies, and the
    // Console says why.
    bench.sent.url = "http://other.test/a".into();
    let outcome = bench
        .send(
            &[(PostResponse, code), (PostResponse, code)],
            answer("http://other.test/a"),
        )
        .await
        .fine();
    assert_eq!(outcome.logs(), ["undefined {} false undefined"; 2]);
    assert_eq!(
        outcome.notices(),
        ["pm.cookies is empty: scripts are not allowed to use the cookies of \"other.test\""]
    );
    // The host can come from a secret variable.
    let secret = api_scripts::ScriptVariable {
        key: "host".into(),
        value: api_scripts::VariableValue::string("other.test"),
        enabled: true,
        secret: true,
        locked: false,
    };
    bench.scopes = api_scripts::ScriptScopes::new(
        None,
        None,
        api_scripts::VariableTable {
            rows: vec![secret],
            ..Default::default()
        },
    );
    let outcome = bench
        .send(&[(PostResponse, code)], answer("http://other.test/a"))
        .await
        .fine();
    assert!(outcome.notices()[0].ends_with("the cookies of \"••••\""));
}

/// The first exchange counts for the `Cookie` header, not the one that answered.
#[tokio::test(flavor = "multi_thread")]
async fn the_cookie_header_of_another_host_stays_hidden() {
    let mut bench = Bench::new();
    let header = |name: &str, value: &str, is_own| api_scripts::SentHeader {
        name: name.into(),
        value: value.into(),
        is_own,
    };
    let code = "console.log(pm.request.headers.get('Cookie'), pm.cookies.toObject(), pm.response.code ?? 'none');";
    let redirected = || Answer::Response(response(ResponseBody::Memory("{}".into())));
    for (url, answer, want) in [
        // From another host to an allowed one.
        ("http://other.test/", redirected(), "undefined {} 200"),
        // The other host got the request but did not answer.
        ("http://other.test/", Answer::Failed, "undefined {} none"),
        ("", Answer::Failed, "undefined {} none"),
        ("http://main.test/", redirected(), "a=s3cret {} 200"),
        ("http://main.test/", Answer::Failed, "a=s3cret {} none"),
    ] {
        bench.sent.url = url.into();
        bench.sent.headers = vec![header("Cookie", "a=s3cret", false)];
        let outcome = bench.send(&[(PostResponse, code)], answer).await.fine();
        assert_eq!(outcome.logs(), [want], "{url}");
    }
    // What the user typed is known to scripts anyway.
    bench.sent.url = "http://other.test/".into();
    bench.sent.headers = vec![header("Cookie", "own=1", true)];
    let outcome = bench
        .send(&[(PostResponse, code)], redirected())
        .await
        .fine();
    assert_eq!(outcome.logs(), ["own=1 {} 200"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn cookies_that_other_scripts_of_the_send_have_set() {
    let bench = Bench::new();
    let list = [
        (
            PreRequest,
            "pm.cookies.jar().set('http://main.test/', 'a', '1', () => {})",
        ),
        (
            PreRequest,
            "pm.cookies.jar().getAll('http://main.test/', (e, all) => console.log(all.map((c) => c.value)))",
        ),
        (PostResponse, "console.log(pm.cookies.get('a'))"),
    ];
    let outcome = bench
        .send(
            &list,
            Answer::Response(response(ResponseBody::Memory("".into()))),
        )
        .await
        .fine();
    assert_eq!(outcome.logs(), [r#"["1"]"#, "1"]);
}
