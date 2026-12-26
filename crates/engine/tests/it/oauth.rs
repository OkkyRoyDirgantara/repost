//! FR-AUTH-03 and FR-AUTH-04: a token for each grant, and a new one when it has expired, from a
//! server that checks everything it gets.

use std::sync::Arc;
use std::time::Duration;

use api_core::json;
use api_core::vars::{Scopes, Variable};
use api_engine::{
    Engine, EngineEvent, ExecutionContext, LoginStep, NewToken, Purpose, RenewableToken,
    SendOutcome, SendSummary, TokenError, TokenEvent,
};
use api_testkit::oauth::{
    CLIENT, OauthServer, PASSWORD, PUBLIC_CLIENT, SECRET, USER, browse, fields, post,
};
use api_testkit::recorder::{Recorder, Reply};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::folder;

const WAIT: Duration = Duration::from_secs(20);

/// A request whose authorization has these attributes. The values are JSON.
fn context(attributes: &[(&str, &str)]) -> ExecutionContext {
    let rows: Vec<String> = attributes
        .iter()
        .map(|(key, value)| format!(r#"{{"key": "{key}", "value": {value}}}"#))
        .collect();
    let text = format!(
        r#"{{"request": {{"method": "GET", "url": "http://127.0.0.1:1/",
             "auth": {{"type": "oauth2", "oauth2": [{}]}}}}}}"#,
        rows.join(", ")
    );
    ExecutionContext::new(json::parse(&text).expect("item"))
}

fn text(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\\\""))
}

struct Run {
    result: Result<NewToken, TokenError>,
    events: Vec<EngineEvent>,
    /// What the browser showed at the end.
    page: Option<(u16, String)>,
}

impl Run {
    fn failure(&self) -> &str {
        match &self.result {
            Err(TokenError::Failed(error)) => &error.message,
            other => panic!("not failed: {other:?}"),
        }
    }
}

/// Asks for a token and opens the login page as soon as it is known.
async fn ask(ctx: ExecutionContext, wait: Duration) -> Run {
    let engine = Engine::new(folder("oauth"));
    let (out, mut incoming) = mpsc::channel(100);
    let cancel = CancellationToken::new();
    let browser = tokio::spawn(async move {
        let (mut events, mut page) = (Vec::new(), None);
        while let Some(event) = incoming.recv().await {
            if let EngineEvent::Login(LoginStep::Open(url)) = &event {
                page = Some(browse(url).await);
            }
            events.push(event);
        }
        (events, page)
    });
    let result = engine.new_token(&ctx, wait, &out, &cancel).await;
    drop(out);
    let (events, page) = browser.await.expect("browser");
    Run {
        result,
        events,
        page,
    }
}

#[tokio::test]
async fn a_client_gets_a_token_of_its_own() {
    let server = OauthServer::start().await;
    for place in ["\"header\"", "\"body\"", "null"] {
        let ctx = context(&[
            ("grant_type", "\"client_credentials\""),
            ("accessTokenUrl", &text(&server.token_url())),
            ("clientId", &text(CLIENT)),
            ("clientSecret", &text(SECRET)),
            ("client_authentication", place),
            ("scope", "\"read write\""),
        ]);
        let run = ask(ctx, WAIT).await;
        let token = run.result.as_ref().expect("a token");
        assert!(token.access_token.starts_with("token-"));
        assert_eq!(token.token_type, "Bearer");
        assert_eq!(token.expires_in, Some(3600));
        assert_eq!(token.scope.as_deref(), Some("read write"));
        assert!(token.refresh_token.is_some());

        let seen = &server.take()[0];
        let form = fields(std::str::from_utf8(&seen.body).unwrap());
        let in_body = place == "\"body\"";
        assert_eq!(form.contains_key("client_secret"), in_body);
        assert_eq!(seen.head_text().contains("Authorization: "), !in_body);
        assert!(seen.head_text().contains("Accept: application/json\r\n"));

        // The Console shows the request and the answer, but none of the secrets.
        let mut purposes = Vec::new();
        for event in &run.events {
            match event {
                EngineEvent::RequestSent(sent) => purposes.push(sent.purpose),
                EngineEvent::ResponseReceived(got) => {
                    assert!(got.masked);
                    purposes.push(got.purpose);
                }
                _ => {}
            }
        }
        assert_eq!(purposes, [Purpose::Token, Purpose::Token]);
        let shown = shown(&run.events);
        for secret in [SECRET, "s3cret", &token.access_token, "again-"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
    }
}

/// All texts of the events.
fn shown(events: &[EngineEvent]) -> String {
    let mut out = String::new();
    for event in events {
        match event {
            EngineEvent::RequestSent(sent) => {
                out.push_str(&sent.url);
                for line in &sent.headers {
                    out.push_str(&format!("{}: {}\n", line.name, line.value));
                }
                out.push_str(&String::from_utf8_lossy(&sent.body.bytes));
            }
            EngineEvent::ResponseReceived(got) => {
                out.push_str(&String::from_utf8_lossy(&got.body.bytes));
            }
            other => out.push_str(&format!("{other:?}\n")),
        }
    }
    out
}

#[tokio::test]
async fn a_password_gets_a_token() {
    let server = OauthServer::start().await;
    let mut ctx = context(&[
        ("grant_type", "\"password_credentials\""),
        ("accessTokenUrl", "\"{{tokens}}\""),
        ("clientId", &text(CLIENT)),
        ("clientSecret", "\"{{secret}}\""),
        ("username", &text(USER)),
        ("password", &text(PASSWORD)),
    ]);
    let variable = |key: &str, value: &str| Variable {
        key: key.into(),
        value: value.into(),
        enabled: true,
        secret: true,
        locked: false,
    };
    ctx.scopes = Scopes {
        environment: Arc::from(vec![
            variable("tokens", &server.token_url()),
            variable("secret", SECRET),
        ]),
        ..Scopes::default()
    };
    let run = ask(ctx, WAIT).await;
    assert!(run.result.is_ok(), "{:?}", run.result);
    assert!(!shown(&run.events).contains(PASSWORD));
}

#[tokio::test]
async fn a_login_in_the_browser_gets_a_token() {
    let server = OauthServer::start().await;
    let cases = [
        // With and without PKCE, with a fixed state, with a client that has no secret.
        ("authorization_code", CLIENT, SECRET, vec![]),
        (
            "authorization_code_with_pkce",
            CLIENT,
            SECRET,
            vec![("client_authentication", "\"body\"")],
        ),
        (
            "authorization_code_with_pkce",
            PUBLIC_CLIENT,
            "",
            vec![
                ("challengeAlgorithm", "\"plain\""),
                ("state", "\"a b&c\""),
                ("redirect_uri", "\"http://localhost/back?from=1\""),
            ],
        ),
        (
            "authorization_code_with_pkce",
            PUBLIC_CLIENT,
            "",
            vec![("challengeAlgorithm", "\"S256\"")],
        ),
    ];
    for (grant, client, secret, more) in cases {
        let (auth_url, token_url) = (text(&server.auth_url()), text(&server.token_url()));
        let (grant, client, secret) = (text(grant), text(client), text(secret));
        let mut attributes = vec![
            ("grant_type", grant.as_str()),
            ("authUrl", &auth_url),
            ("accessTokenUrl", &token_url),
            ("clientId", &client),
            ("clientSecret", &secret),
            ("scope", "\"a b\""),
        ];
        attributes.extend(more);
        let run = ask(context(&attributes), WAIT).await;
        assert!(run.result.is_ok(), "{grant}: {:?}", run.result);
        let (status, page) = run.page.expect("a page");
        assert_eq!(status, 200);
        assert!(page.contains("You are logged in"), "{page}");
        assert!(!page.contains("code+"), "{page}");
        let steps: Vec<&LoginStep> = run
            .events
            .iter()
            .filter_map(|event| match event {
                EngineEvent::Login(step) => Some(step),
                _ => None,
            })
            .collect();
        assert!(matches!(
            steps[..],
            [LoginStep::Open(_), LoginStep::Answered]
        ));
        assert!(!shown(&run.events).contains("code_verifier=token"));
    }
}

fn login_of(server: &OauthServer) -> ExecutionContext {
    context(&[
        ("grant_type", "\"authorization_code\""),
        ("authUrl", &text(&server.auth_url())),
        ("accessTokenUrl", &text(&server.token_url())),
        ("clientId", &text(CLIENT)),
        ("clientSecret", &text(SECRET)),
    ])
}

#[tokio::test]
async fn an_answer_with_another_state_is_refused_and_the_login_goes_on() {
    let server = OauthServer::start().await;
    server.login_instead("code=stolen&state=other");
    let run = ask(login_of(&server), Duration::from_millis(600)).await;
    assert_eq!(run.result, Err(TokenError::TimedOut));
    let refused = |event: &EngineEvent| matches!(event, EngineEvent::Login(LoginStep::Refused));
    assert!(run.events.iter().any(refused));
    let (status, page) = run.page.expect("a page");
    assert_eq!(status, 400);
    assert!(page.contains("This answer was refused"), "{page}");
    assert!(server.take().is_empty(), "nothing was asked with that code");
}

#[tokio::test]
async fn a_refused_login_says_why() {
    let server = OauthServer::start().await;
    server.login_instead("error=access_denied&error_description=The+user+said+no&state=STATE");
    let run = ask(login_of(&server), WAIT).await;
    let failure = run.failure();
    assert!(
        failure.contains("The user said no (access_denied)"),
        "{failure}"
    );
    let (_, page) = run.page.expect("a page");
    assert!(page.contains("The login did not work"), "{page}");
    // The words of the server are not put into the page.
    assert!(!page.contains("said no"), "{page}");
}

#[tokio::test]
async fn cancelling_closes_the_door() {
    let server = OauthServer::start().await;
    let engine = Engine::new(folder("oauth"));
    let (out, mut events) = mpsc::channel(100);
    let cancel = CancellationToken::new();
    let ctx = login_of(&server);
    let ask = engine.new_token(&ctx, WAIT, &out, &cancel);
    let user = async {
        let Some(EngineEvent::Login(LoginStep::Open(url))) = events.recv().await else {
            panic!("no login");
        };
        cancel.cancel();
        url
    };
    let (result, url) = tokio::join!(ask, user);
    assert_eq!(result, Err(TokenError::Cancelled));
    let callback = &fields(url.split_once('?').unwrap().1)["redirect_uri"];
    let port = callback.strip_prefix("http://").unwrap();
    assert!(tokio::net::TcpStream::connect(port).await.is_err());
}

#[tokio::test]
async fn what_goes_wrong_at_the_server_is_told() {
    let server = OauthServer::start().await;
    let ctx = || {
        context(&[
            ("grant_type", "\"client_credentials\""),
            ("accessTokenUrl", &text(&server.token_url())),
            ("clientId", &text(CLIENT)),
            ("clientSecret", &text("wrong")),
        ])
    };
    let run = ask(ctx(), WAIT).await;
    assert!(run.failure().contains("who are you (invalid_client)"));

    let form = [("Content-Type", "application/x-www-form-urlencoded")];
    let cases = [
        // GitHub reports its errors with the status 200.
        (
            Reply::new(200, &form, b"error=bad_code&error_description=Old+code"),
            "Old code (bad_code)",
        ),
        (
            Reply::new(200, &[], b"<html>hello</html>"),
            "without an access token",
        ),
        (Reply::new(500, &[], b"oops"), "status 500"),
        (
            Reply::new(307, &[("Location", "http://evil.test/t?x=1")], b""),
            "\"http://evil.test/t\"",
        ),
        // A secret that the server repeats stays hidden.
        (
            Reply::new(400, &form, b"error=no&error_description=wrong"),
            "gave no token",
        ),
    ];
    for (reply, part) in cases {
        server.answer_instead(reply);
        let run = ask(ctx(), WAIT).await;
        let failure = run.failure();
        assert!(failure.contains(part), "{failure}");
    }
    server.answer_instead(Reply::new(200, &form, b"access_token=gho%5F1&scope=repo"));
    let token = ask(ctx(), WAIT).await.result.expect("a token");
    assert_eq!(token.access_token, "gho_1");
    assert_eq!((token.token_type.as_str(), token.expires_in), ("", None));
}

#[tokio::test]
async fn more_parameters_go_where_they_belong() {
    let server = OauthServer::start().await;
    let ctx = context(&[
        ("grant_type", "\"client_credentials\""),
        ("accessTokenUrl", &text(&server.token_url())),
        ("clientId", &text(CLIENT)),
        ("clientSecret", &text(SECRET)),
        (
            "tokenRequestParams",
            r#"[{"key": "audience", "value": "https://a/{{no}}", "enabled": true, "send_as": "request_body"},
                {"key": "X-Tenant", "value": "t1", "send_as": "request_header"},
                {"key": "v", "value": "1 2", "send_as": "request_url"},
                {"key": "off", "value": "1", "enabled": false, "send_as": "request_body"}]"#,
        ),
    ]);
    // The path has no query in the server, so this also says that the URL still works.
    assert!(ask(ctx, WAIT).await.result.is_ok());
    let seen = &server.take()[0];
    let head = seen.head_text();
    assert!(
        head.starts_with("POST /token?v=1%202 HTTP/1.1\r\n"),
        "{head}"
    );
    assert!(head.contains("X-Tenant: t1\r\n"), "{head}");
    let form = fields(std::str::from_utf8(&seen.body).unwrap());
    assert_eq!(form["audience"], "https://a/{{no}}");
    assert!(!form.contains_key("off"));
}

#[tokio::test]
async fn a_form_that_is_not_complete_is_not_sent() {
    let cases: [(&[(&str, &str)], &str); 7] = [
        (
            &[("grant_type", "\"client_credentials\"")],
            "access token URL",
        ),
        (&[("accessTokenUrl", "\"http://127.0.0.1:1\"")], "client ID"),
        (
            &[
                ("accessTokenUrl", "\"http://127.0.0.1:1\""),
                ("clientId", "\"a\""),
            ],
            "auth URL",
        ),
        (
            &[
                ("accessTokenUrl", "\"http://127.0.0.1:1\""),
                ("clientId", "\"a\""),
                ("authUrl", "\"file:///etc/passwd\""),
            ],
            "must start with",
        ),
        (
            &[
                ("accessTokenUrl", "\"http://127.0.0.1:1\""),
                ("clientId", "\"a\""),
                ("redirect_uri", "\"https://oauth.pstmn.io/v1/callback\""),
            ],
            "address of this computer",
        ),
        (&[("grant_type", "\"implicit\"")], "client ID"),
        (
            &[("grant_type", "\"device\"")],
            "\"device\" is not supported",
        ),
    ];
    for (attributes, part) in cases {
        let run = ask(context(attributes), WAIT).await;
        let failure = run.failure();
        assert!(failure.contains(part), "{failure}");
        assert!(run.events.is_empty());
    }
}

#[tokio::test]
async fn the_token_goes_into_the_request() {
    let recorder = Recorder::start().await;
    let url = recorder.server.url("/a?access_token=old&b=1");
    let cases = [
        ("", "GET /a?b=1 HTTP/1.1", Some("Bearer t1")),
        (
            r#", {"key": "addTokenTo", "value": "queryParams"}"#,
            "GET /a?b=1&access_token=t1 HTTP/1.1",
            None,
        ),
        (
            r#", {"key": "headerPrefix", "value": " Token "}"#,
            "GET /a?b=1 HTTP/1.1",
            Some("Token t1"),
        ),
        (
            r#", {"key": "headerPrefix", "value": ""}"#,
            "GET /a?b=1 HTTP/1.1",
            Some("t1"),
        ),
        // The secret of the client is not needed for this, so it may be locked.
        (
            r#", {"key": "clientSecret", "value": {"$secret": "gone"}}"#,
            "GET /a?b=1 HTTP/1.1",
            Some("Bearer t1"),
        ),
    ];
    for (more, line, header) in cases {
        let item = format!(
            r#"{{"request": {{"method": "GET", "url": "{url}",
                 "header": [{{"key": "authorization", "value": "mine"}}],
                 "auth": {{"type": "oauth2", "oauth2": [{{"key": "accessToken", "value": "t1"}}{more}]}}}}}}"#
        );
        let engine = Engine::new(folder("oauth"));
        let (out, _events) = mpsc::channel(100);
        let ctx = ExecutionContext::new(json::parse(&item).expect("item"));
        let done = engine.send(ctx, out, CancellationToken::new()).await;
        assert_eq!(done.outcome, SendOutcome::Completed);
        let head = recorder.script.take()[0].head_text();
        assert!(head.starts_with(line), "{head}");
        let sent = head
            .lines()
            .find_map(|line| line.strip_prefix("Authorization: "));
        assert_eq!(sent, header, "{head}");
        assert!(!head.contains("mine"), "{head}");
    }
}

#[tokio::test]
async fn the_implicit_grant_brings_the_token_with_the_browser() {
    let server = OauthServer::start().await;
    let login = |instead: Option<&str>| {
        if let Some(instead) = instead {
            server.login_instead(instead);
        }
        // Neither a token URL nor a secret is needed.
        context(&[
            ("grant_type", "\"implicit\""),
            ("redirect_uri", "\"http://localhost/cb?from=1\""),
            ("authUrl", &text(&server.auth_url())),
            ("clientId", &text(PUBLIC_CLIENT)),
        ])
    };
    let run = ask(login(None), WAIT).await;
    let token = run.result.as_ref().unwrap();
    assert_eq!(token.access_token, "token-1-abc/def");
    assert_eq!(
        (&*token.token_type, token.expires_in),
        ("Bearer", Some(3600))
    );
    assert!(token.refresh_token.is_none() && token.renewal.is_none());
    let (status, page) = run.page.expect("a page");
    assert_eq!(status, 200);
    assert!(page.starts_with("You are logged in\n"), "{page}");
    assert!(server.take().is_empty(), "there is no second request");

    let run = ask(login(Some("error=access_denied&state=STATE")), WAIT).await;
    assert!(run.failure().contains("access_denied"));

    let stolen = login(Some("access_token=stolen&state=other"));
    let run = ask(stolen, Duration::from_millis(600)).await;
    assert_eq!(run.result, Err(TokenError::TimedOut));
    assert_eq!(run.page.expect("a page").0, 400);
}

#[tokio::test]
async fn only_the_implicit_grant_takes_a_token_from_a_page() {
    let server = OauthServer::start().await;
    let engine = Engine::new(folder("oauth"));
    let (out, mut events) = mpsc::channel(100);
    let cancel = CancellationToken::new();
    let ctx = login_of(&server);
    let wait = Duration::from_millis(500);
    let ask = engine.new_token(&ctx, wait, &out, &cancel);
    let page = async {
        let Some(EngineEvent::Login(LoginStep::Open(url))) = events.recv().await else {
            panic!("no login");
        };
        let query = fields(url.split_once('?').unwrap().1);
        let form = format!("code=x&access_token=x&state={}", query["state"]);
        post(&query["redirect_uri"], &form).await
    };
    let (result, (status, _)) = tokio::join!(ask, page);
    assert_eq!(result, Err(TokenError::TimedOut));
    assert_eq!(status, 404);
}

/// A request to `api` with a token that the server gave, and that ended long ago.
async fn expired(server: &OauthServer, api: &Recorder, more: &[(&str, &str)]) -> ExecutionContext {
    let (token_url, client, secret) = (text(&server.token_url()), text(CLIENT), text(SECRET));
    let (user, password) = (text(USER), text(PASSWORD));
    let mut attributes = vec![
        ("grant_type", "\"password_credentials\""),
        ("accessTokenUrl", &*token_url),
        ("username", &*user),
        ("password", &*password),
        ("clientId", &*client),
        ("clientSecret", &*secret),
    ];
    attributes.extend(more);
    let run = ask(context(&attributes), WAIT).await;
    let token = run.result.expect("a token");
    server.take();
    let item = format!(
        r#"{{"request": {{"method": "GET", "url": "{}",
             "auth": {{"type": "oauth2", "oauth2": [{{"key": "accessToken", "value": "{}"}}]}}}}}}"#,
        api.server.url("/data"),
        token.access_token
    );
    let mut ctx = ExecutionContext::new(json::parse(&item).unwrap());
    ctx.token = Some(RenewableToken {
        id: "t1".into(),
        name: "CRM".into(),
        refresh_token: token.refresh_token.unwrap(),
        renewal: token.renewal.unwrap(),
        expires_at: 1_000,
        obtained_at: 500,
    });
    ctx
}

async fn send(engine: &Engine, ctx: &ExecutionContext) -> (SendSummary, Vec<EngineEvent>) {
    let (out, mut incoming) = mpsc::channel(500);
    let done = engine.send(ctx.clone(), out, CancellationToken::new());
    let done = tokio::time::timeout(WAIT, done).await.expect("an end");
    let mut events = Vec::new();
    while let Ok(event) = incoming.try_recv() {
        events.push(event);
    }
    (done, events)
}

/// The logins that the API has got since the last call.
fn tokens_of(api: &Recorder) -> Vec<String> {
    let requests = api.script.take();
    let login = |head: &[u8]| {
        let head = String::from_utf8_lossy(head).into_owned();
        let mut lines = head.lines();
        let login = lines.find_map(|line| line.strip_prefix("Authorization: "));
        login.unwrap_or_default().to_owned()
    };
    requests
        .iter()
        .map(|request| login(&request.head))
        .collect()
}

fn token_events(events: &[EngineEvent]) -> Vec<&TokenEvent> {
    let tokens = events.iter().filter_map(|event| match event {
        EngineEvent::Token(event) => Some(event),
        _ => None,
    });
    tokens.collect()
}

#[tokio::test]
async fn a_token_that_has_expired_is_renewed_before_the_request() {
    let (server, api) = (OauthServer::start().await, Recorder::start().await);
    let extra = r#"[{"key": "tenant", "value": "7", "send_as": "request_body"}]"#;
    let ctx = expired(&server, &api, &[("refreshRequestParams", extra)]).await;
    let engine = Engine::new(folder("oauth"));

    let (done, events) = send(&engine, &ctx).await;
    assert_eq!(done.outcome, SendOutcome::Completed);
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);
    assert_eq!(tokens_of(&api), ["Bearer token-2-abcdef"]);
    let asked = server.take();
    assert_eq!(asked.len(), 1);
    let form = fields(std::str::from_utf8(&asked[0].body).unwrap());
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "again-1-abcdef");
    assert_eq!(form["tenant"], "7");
    let news = token_events(&events);
    let [
        TokenEvent::Renewed {
            id,
            token,
            obtained_at,
        },
    ] = news[..]
    else {
        panic!("{news:?}");
    };
    assert_eq!((&**id, &*token.access_token), ("t1", "token-2-abcdef"));
    assert_eq!(token.refresh_token.as_deref(), Some("again-2-abcdef"));
    assert!(token.expires_at(*obtained_at).unwrap() > *obtained_at + 3_000_000);
    // The Console shows the request for the token, but no token.
    let shown = shown(&events);
    assert!(shown.contains("refresh_token"), "{shown}");
    for secret in ["again-1-abcdef", "token-2-abcdef", "again-2-abcdef"] {
        assert!(!shown.contains(secret), "{secret}: {shown}");
    }

    // The store did not write it yet: the next request still names the old one.
    let (_, events) = send(&engine, &ctx).await;
    assert!(token_events(&events).is_empty());
    assert_eq!(tokens_of(&api), ["Bearer token-2-abcdef"]);
    assert!(server.take().is_empty());

    // The user got another one meanwhile, which is good for a while.
    let mut newer = ctx.clone();
    newer.token.as_mut().unwrap().obtained_at = i64::MAX - 1;
    newer.token.as_mut().unwrap().expires_at = i64::MAX;
    send(&engine, &newer).await;
    assert_eq!(tokens_of(&api), ["Bearer token-1-abcdef"]);
}

#[tokio::test]
async fn many_requests_renew_a_token_once() {
    let (server, api) = (OauthServer::start().await, Recorder::start().await);
    let ctx = expired(&server, &api, &[]).await;
    let engine = Engine::new(folder("oauth"));
    let sends = (0..8).map(|_| send(&engine, &ctx));
    let mut all = Vec::new();
    for done in futures_of(sends).await {
        assert_eq!(done.0.outcome, SendOutcome::Completed);
        assert!(done.0.warnings.is_empty());
        all.extend(done.1);
    }
    assert_eq!(token_events(&all).len(), 1);
    assert_eq!(server.take().len(), 1);
    assert_eq!(tokens_of(&api), ["Bearer token-2-abcdef"; 8]);
}

/// All of them at the same time.
async fn futures_of<F: Future>(work: impl Iterator<Item = F>) -> Vec<F::Output> {
    let mut work: Vec<_> = work.map(|f| (Box::pin(f), None)).collect();
    std::future::poll_fn(|cx| {
        for (future, done) in &mut work {
            if done.is_none()
                && let std::task::Poll::Ready(output) = future.as_mut().poll(cx)
            {
                *done = Some(output);
            }
        }
        match work.iter().all(|(_, done)| done.is_some()) {
            true => std::task::Poll::Ready(()),
            false => std::task::Poll::Pending,
        }
    })
    .await;
    work.into_iter().filter_map(|(_, done)| done).collect()
}

#[tokio::test]
async fn a_token_that_can_not_be_renewed_is_sent_as_it_is() {
    let (server, api) = (OauthServer::start().await, Recorder::start().await);
    let mut ctx = expired(&server, &api, &[]).await;
    ctx.token.as_mut().unwrap().refresh_token = "used-before".into();
    let engine = Engine::new(folder("oauth"));
    let (done, events) = send(&engine, &ctx).await;
    assert_eq!(done.outcome, SendOutcome::Completed);
    assert_eq!(tokens_of(&api), ["Bearer token-1-abcdef"]);
    let [warning] = &done.warnings[..] else {
        panic!("{:?}", done.warnings);
    };
    assert!(warning.contains("\"CRM\" has expired"), "{warning}");
    assert!(warning.contains("unknown refresh token"), "{warning}");
    let failed = TokenEvent::Failed { name: "CRM".into() };
    assert_eq!(token_events(&events), [&failed]);

    // Cancelled while it waits for the token: nothing goes to the API.
    server.answer_instead(Reply {
        bytes: Vec::new(),
        ..Reply::new(200, &[], b"")
    });
    let cancel = CancellationToken::new();
    let (out, _events) = mpsc::channel(500);
    let stop = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        cancel.cancel();
    };
    let (done, ()) = tokio::join!(engine.send(ctx, out, cancel.clone()), stop);
    assert_eq!(done.outcome, SendOutcome::Cancelled);
    assert!(tokens_of(&api).is_empty());
}

#[tokio::test]
async fn a_token_that_is_still_good_stays() {
    let (server, api) = (OauthServer::start().await, Recorder::start().await);
    let mut ctx = expired(&server, &api, &[]).await;
    ctx.token.as_mut().unwrap().expires_at = i64::MAX;
    let engine = Engine::new(folder("oauth"));
    let (_, events) = send(&engine, &ctx).await;
    assert!(token_events(&events).is_empty() && server.take().is_empty());
    assert_eq!(tokens_of(&api), ["Bearer token-1-abcdef"]);
}
