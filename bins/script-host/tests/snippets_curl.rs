//! FR-GEN-01: a cURL snippet with its secrets shown sends what the application sends.
//!
//! Every request goes out twice to a recorder on 127.0.0.1: through the engine, and by running
//! the snippet with the curl and the shells of this computer.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;
mod snippets_common;

use std::process::Stdio;

use api_engine::http::body::{Body, FormPart, Language, PartValue};
use api_engine::http::request::AuthStep;
use api_engine::http::{Engine, Request};
use api_scripts::snippets::{OptionValue, SnippetError, SnippetOptions, Snippets, variant};
use api_testkit::recorder::{Recorder, Reply};
use lock_common::Folder;
use snippets_common::program;
use snippets_common::wire::{Random, for_snippet, raw, seen, squeeze, text};

struct Lab {
    recorder: Recorder,
    engine: Engine,
    snippets: Snippets,
    folder: Folder,
}

impl Lab {
    async fn new() -> Self {
        let folder = Folder::new("snippets-curl");
        Self {
            recorder: Recorder::start().await,
            engine: Engine::new(folder.0.join("bodies")),
            snippets: Snippets::new(program().into()),
            folder,
        }
    }

    async fn run(&self, shell: &str, snippet: &str) -> std::process::Output {
        let mut command = tokio::process::Command::new(shell);
        command
            .args(["-c", snippet])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            // Without the settings of the person for curl.
            .env("HOME", &self.folder.0)
            .current_dir(&self.folder.0)
            .stdin(Stdio::null());
        command.output().await.unwrap()
    }

    /// Sends the request in every way and compares what arrived.
    async fn compare(&self, name: &str, path: &str, build: impl Fn(&str) -> Request) {
        let url = self.recorder.server.url(path);
        let request = build(&url);
        let is_digest =
            matches!(&request.auth, Some(AuthStep::Sign { kind, .. }) if kind == "digest");
        let challenge = || {
            let ask = "Digest realm=\"r\", nonce=\"n\", qop=\"auth\", algorithm=MD5";
            let reply = Reply::new(401, &[("WWW-Authenticate", ask)], b"");
            self.recorder.script.replies(is_digest.then_some(reply));
        };

        challenge();
        let (out, mut events) = tokio::sync::mpsc::channel(64);
        let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
        self.engine.send(&request, &out, &Default::default()).await;
        drop(out);
        drain.await.unwrap();
        let input = for_snippet(&self.engine, &url, &request).await;
        let sent = self.recorder.script.take();
        let original = sent.last().expect("the engine sent nothing").clone();

        for set in [
            &[][..],
            &[("multiLine", OptionValue::Switch(false))],
            &[
                ("longFormat", OptionValue::Switch(false)),
                ("silent", OptionValue::Switch(true)),
            ],
        ] {
            let mut options = SnippetOptions::default();
            set.iter()
                .for_each(|(id, value)| options.set(id, value.clone()));
            let curl = variant("curl/cURL").unwrap();
            let snippet = self.snippets.ask(curl, &options, input.clone()).await;
            let snippet = snippet.unwrap_or_else(|e| panic!("{name}: {e}")).text;
            if is_digest {
                // The recorder does not check the password, so the argument is looked at.
                let show = format!("curl() {{ printf '%s\\n' \"$@\"; }}; {snippet}");
                let shown = self.run("/bin/bash", &show).await.stdout;
                let login = input.login.as_ref().unwrap();
                let user = format!("\n{}:{}\n", login.username, login.password);
                assert!(String::from_utf8_lossy(&shown).contains(&user), "{snippet}");
            }
            for shell in ["/bin/bash", "/bin/zsh"] {
                challenge();
                let output = self.run(shell, &snippet).await;
                let sent = self.recorder.script.take();
                assert!(
                    output.status.success() && !sent.is_empty(),
                    "{name}: {}\n{snippet}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let mut got = seen(sent.last().unwrap(), &input.headers);
                let mut expected = seen(&original, &input.headers);
                if is_digest {
                    // The answer to the challenge has a number that every client makes itself.
                    let is_login = |(name, _): &(String, String)| name == "authorization";
                    let at = got.headers.iter().position(is_login).expect("a login");
                    let (_, value) = got.headers.remove(at);
                    assert!(value.starts_with("Digest username=\"us er\""), "{value}");
                    expected.headers.retain(|header| !is_login(header));
                }
                if set.first().is_some_and(|(id, _)| *id == "multiLine") {
                    squeeze(&mut got);
                    squeeze(&mut expected);
                }
                assert_eq!(got, expected, "{name}\n{snippet}");
            }
        }
        println!("  {name}");
    }
}

const NASTY: &str = "q\" 's' `id` $(id) ${HOME} $HOME \\ \\n \\\\ !! # % %41 %s {0} [1] ; & | < > * ? ~ = @ é 日本 😀";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn curl_sends_what_the_application_sends() {
    let lab = Lab::new().await;
    let lines = format!("one\n\ttwo\r\n{NASTY}\n\nlast ");

    // Methods and addresses.
    for method in [
        "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "M-SEARCH", "PROPFIND",
    ] {
        lab.compare(method, "/a/b?c=d", |url| Request::new(method, url))
            .await;
    }
    for path in [
        "/",
        "/a b/é/日本/{x}/[y]/c'd\"e/`f`/$(g)/h;i",
        "/a/../b/./c",
        "/a/%2e%2e/b%2Fc",
        "/q?a=1&b=two words&c=%20x&flag&empty=&é=日本&d=a%2Bb+c&e=[1]&f={g}&h=x=y&a=2",
        "/q?a='x'&b=\"y\"&c=`id`&d=$(id)&e=$HOME&f=a\\b&g=100%&h=a,b:c/d@e",
        "/q?",
        "/a#fragment",
    ] {
        lab.compare(path, path, |url| Request::new("GET", url))
            .await;
    }

    // Headers.
    lab.compare("headers", "/", |url| {
        Request::new("GET", url)
            .header("X-Plain", "a")
            .header("x-plain", "second")
            .header("X-Nasty", &NASTY[..NASTY.find('é').unwrap()])
            .header("X-Unicode", "é 日本 😀")
            .header("X-Empty", "")
            .header("User-Agent", "own/1.0 \"x\"")
            .header("Accept", "text/html")
            .header("Cookie", "a=b; c=\"d e\"")
    })
    .await;

    // Bodies.
    lab.compare("text", "/", |url| {
        Request::new("POST", url).body(raw(&lines, Language::Text))
    })
    .await;
    for keep in [false, true] {
        lab.compare(&format!("GET with a body, kept: {keep}"), "/", |url| {
            let mut request = Request::new("GET", url).body(raw("x", Language::Text));
            request.settings.disable_body_pruning = keep;
            request
        })
        .await;
    }
    let json = "{\n  \"a\": 12345678901234567890, \"b\": 1.50,\n  \"c\": \"it's \\u0027; id; \\\\ \\\"x  y\\\" é\",\n  \"d\": [ true , null ]\n}";
    lab.compare("json", "/", |url| {
        Request::new("POST", url).body(raw(&json.replace("it's", "its"), Language::Json))
    })
    .await;
    lab.compare("json with a quote", "/", |url| {
        Request::new("POST", url).body(raw(json, Language::Json))
    })
    .await;
    lab.compare("starts with @", "/", |url| {
        Request::new("POST", url).body(raw("@/etc/hosts", Language::Text))
    })
    .await;
    lab.compare("control characters", "/", |url| {
        Request::new("POST", url).body(raw(
            "a\u{3}b\u{1b}[31mc\u{7f}d\u{9b}e\u{85}0",
            Language::Text,
        ))
    })
    .await;
    lab.compare("own type", "/", |url| {
        Request::new("PUT", url)
            .header(
                "content-type",
                "application/vnd.api+json; charset=\"utf-8\"",
            )
            .body(raw("{}", Language::Json))
    })
    .await;
    lab.compare("no type", "/", |url| {
        let mut request = Request::new("POST", url).body(raw("x", Language::Text));
        request
            .settings
            .disabled_headers
            .insert("content-type".into());
        request
    })
    .await;
    lab.compare("form", "/", |url| {
        Request::new("POST", url).body(Body::UrlEncoded(vec![
            ("a".into(), "1".into()),
            ("b c".into(), NASTY.into()),
            ("lines".into(), lines.clone()),
            ("a+b=c&d".into(), "%41 + @x".into()),
            ("empty".into(), String::new()),
        ]))
    })
    .await;

    let file = lab.folder.0.join("a 'b' \"c\" $(d) é.txt");
    std::fs::write(&file, b"file\n\x00\xff\r\nend\n").unwrap();
    let plain = lab.folder.0.join("data.json");
    std::fs::write(&plain, b"{}").unwrap();
    lab.compare("file", "/", |url| {
        Request::new("POST", url).body(Body::File(file.clone()))
    })
    .await;
    lab.compare("form with parts", "/", |url| {
        let mut typed = text("json", "{\"x\": \"y\\\\z\"}");
        typed.content_type = Some("application/json; charset=utf-8".into());
        let files = FormPart {
            value: PartValue::Files(vec![plain.clone()]),
            ..text("file", "")
        };
        let own_type = FormPart {
            value: PartValue::Files(vec![plain.clone()]),
            content_type: Some("text/csv".into()),
            ..text("typed file", "")
        };
        Request::new("POST", url).body(Body::FormData(vec![
            text("a", "1"),
            text("nasty", NASTY),
            text("lines", &lines),
            text("@looks", "@/etc/hosts"),
            text("less", "</etc/hosts"),
            text("type", "x;type=text/html"),
            text("n'a$(m)e", ""),
            typed,
            files,
            own_type,
        ]))
    })
    .await;
    lab.compare("graphql", "/", |url| {
        Request::new("POST", url).body(Body::GraphQl {
            query: Some("query Q($id: ID!) {\n  item(id: $id, s: \"it's\") { name }\n}".into()),
            operation_name: Some("Q".into()),
            variables: Some("{ \"id\": 12345678901234567890 }".into()),
        })
    })
    .await;
    lab.compare("graphql, query only", "/", |url| {
        Request::new("POST", url).body(Body::GraphQl {
            query: Some("{ a }".into()),
            operation_name: None,
            variables: None,
        })
    })
    .await;

    // Authorization.
    let secret = "p\"a's$(s)`w`\\d";
    lab.compare("basic", "/", |url| {
        Request::new("GET", url).auth("basic", [("username", "us er"), ("password", secret)])
    })
    .await;
    lab.compare("bearer", "/", |url| {
        Request::new("GET", url).auth("bearer", [("token", "abc.def'$(id)")])
    })
    .await;
    lab.compare("api key", "/", |url| {
        Request::new("GET", url).auth(
            "apikey",
            [("key", "X-Key"), ("value", "k'1"), ("in", "header")],
        )
    })
    .await;
    lab.compare("digest", "/", |url| {
        Request::new("GET", url).auth("digest", [("username", "us er"), ("password", secret)])
    })
    .await;
}

/// Runs for 5 seconds, or for `FUZZ_SECONDS`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn random_requests() {
    let lab = Lab::new().await;
    let number = |name: &str| std::env::var(name).ok().and_then(|text| text.parse().ok());
    let mut random = Random(number("FUZZ_SEED").unwrap_or(0xc0de_5eed_1234));
    let limit = std::time::Duration::from_secs(number("FUZZ_SECONDS").unwrap_or(5));
    let start = std::time::Instant::now();
    let (mut count, mut refused) = (0, std::collections::BTreeMap::<String, usize>::new());
    while start.elapsed() < limit {
        let parts = lab.folder.0.join("parts");
        std::fs::create_dir(&parts).unwrap();
        let path = format!("/{}?{}={}", random.text(4), random.text(2), random.text(4));
        // The engine leaves out a parameter that is only `null`, as Postman does.
        let mut url = lab.recorder.server.url(&path.replace("null", "nil"));
        if random.below(6) == 0 {
            let login = random.line(3).replace(['/', '?', '#', '@', '\\'], "");
            url = url.replacen("://", &format!("://{login}:{}@", random.below(100)), 1);
        }
        let request = random.request(&url, &parts);
        if let Err(why) = lab.compare_once(&mut random, &url, &request).await {
            *refused.entry(why).or_default() += 1;
        } else {
            count += 1;
        }
        std::fs::remove_dir_all(&parts).unwrap();
    }
    println!("{count} requests are equal, refused: {refused:#?}");
    assert!(count > 20);
}

impl Lab {
    /// One random request in one shell with one set of options. An error is a refusal.
    async fn compare_once(
        &self,
        random: &mut Random,
        url: &str,
        request: &Request,
    ) -> Result<(), String> {
        let (out, mut events) = tokio::sync::mpsc::channel(64);
        let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
        self.engine.send(request, &out, &Default::default()).await;
        drop(out);
        drain.await.unwrap();
        let sent = self.recorder.script.take();
        let Some(original) = sent.last() else {
            return Err("the engine sends nothing".into());
        };
        let input = for_snippet(&self.engine, url, request).await;
        let mut options = SnippetOptions::default();
        for id in ["multiLine", "longFormat", "silent"] {
            options.set(id, OptionValue::Switch(random.below(2) == 0));
        }
        let curl = variant("curl/cURL").unwrap();
        let answer = self.snippets.ask(curl, &options, input.clone()).await;
        let snippet = match answer {
            Ok(snippet) => snippet.text,
            Err(SnippetError::Unsupported(why)) => return Err(why.into()),
            Err(error) => panic!("{error}: {:?} {url}", input.headers),
        };
        let shell = random.pick(&["/bin/bash", "/bin/zsh"]);
        let output = self.run(shell, &snippet).await;
        let sent = self.recorder.script.take();
        let story = || {
            let errors = String::from_utf8_lossy(&output.stderr);
            format!("{errors}\n{snippet}\n{:?}", original.head_text())
        };
        assert!(output.status.success() && sent.len() == 1, "{}", story());
        let mut got = seen(&sent[0], &input.headers);
        let mut expected = seen(original, &input.headers);
        squeeze(&mut got);
        squeeze(&mut expected);
        assert_eq!(got, expected, "{}", story());
        Ok(())
    }
}
