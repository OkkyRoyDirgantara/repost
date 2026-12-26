//! Snippets of Python, Go, PHP and JavaScript that really run and send what the application
//! sends. The programs of these languages are not part of the build, so this test has to be asked
//! for. It fails when one of them is missing:
//!
//! `cargo test -p script-host --test snippets_languages -- --ignored --nocapture`
//!
//! Axios is compared too when `NODE_PATH` names a folder with the npm packages `axios`,
//! `form-data` and `qs`. The output says how often each language was compared.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;
mod snippets_common;

use std::collections::BTreeMap;
use std::time::Duration;

use api_engine::http::body::Body;
use api_engine::http::url::percent_decode;
use api_engine::http::{Engine, Request};
use api_scripts::snippets::{
    OptionValue, SnippetError, SnippetOptions, Snippets, Variant, variant,
};
use api_testkit::recorder::Recorder;
use lock_common::Folder;
use serde_json::{Value, json};
use snippets_common::program;
use snippets_common::wire::{Content, Random, Seen, for_snippet, seen, squeeze};

/// The snippet, the name of its file, and the program with its arguments.
const LANGUAGES: [(&str, &str, &[&str]); 4] = [
    ("python/Requests", "s.py", &["python3", "-W", "ignore"]),
    ("go/Native", "s.go", &["go", "run"]),
    ("php/cURL", "s.php", &["php", "-d", "display_errors=1"]),
    ("javascript/Fetch", "s.mjs", &["node"]),
];

struct Lab {
    recorder: Recorder,
    engine: Engine,
    snippets: Snippets,
    folder: Folder,
}

enum Nothing {
    Refused(&'static str),
    /// What the application sends, and what the program printed.
    Sent(Box<Seen>, String),
}

impl Lab {
    /// What the application sends and what the snippet sends, or why there is nothing to compare.
    async fn both(
        &self,
        variant: &'static Variant,
        (file, run): (&str, &[&str]),
        url: &str,
        request: &Request,
    ) -> Result<(Box<Seen>, Box<Seen>, String), Nothing> {
        let (out, mut events) = tokio::sync::mpsc::channel(64);
        let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
        self.engine.send(request, &out, &Default::default()).await;
        drop(out);
        drain.await.unwrap();
        let sent = self.recorder.script.take();
        let original = sent
            .last()
            .ok_or(Nothing::Refused("the engine sends nothing"))?;
        let input = for_snippet(&self.engine, url, request).await;
        let mut expected = seen(original, &input.headers);
        squeeze(&mut expected);
        let options = SnippetOptions::default();
        let snippet = match self.snippets.ask(variant, &options, input.clone()).await {
            Ok(snippet) => snippet.text,
            Err(SnippetError::Unsupported(why)) => return Err(Nothing::Refused(why)),
            Err(error) => panic!("{}: {error}", variant.id),
        };
        let path = self.folder.0.join(file);
        std::fs::write(&path, &snippet).unwrap();
        let mut command = tokio::process::Command::new(run[0]);
        command
            .args(&run[1..])
            .arg(&path)
            .current_dir(&self.folder.0);
        command.kill_on_drop(true);
        // Node waits for the end of a connection that nobody uses any more.
        let limit = Duration::from_secs(10);
        let printed = match tokio::time::timeout(limit, command.output()).await {
            Ok(output) => {
                let output = output.unwrap_or_else(|e| panic!("this test needs {}: {e}", run[0]));
                [output.stdout, output.stderr].concat()
            }
            Err(_) => b"stopped after 10 s".to_vec(),
        };
        let sent = self.recorder.script.take();
        let story = format!("{}\n{snippet}", String::from_utf8_lossy(&printed));
        let Some(got) = sent.last() else {
            return Err(Nothing::Sent(Box::new(expected), story));
        };
        let mut got = seen(got, &input.headers);
        squeeze(&mut got);
        Ok((Box::new(expected), Box::new(got), story))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs python3 with requests, go, php and node: cargo test -p script-host --test snippets_languages -- --ignored --nocapture"]
async fn snippets_send_what_the_application_sends() {
    let folder = Folder::new("snippets-languages");
    let lab = Lab {
        recorder: Recorder::start().await,
        engine: Engine::new(folder.0.join("bodies")),
        snippets: Snippets::new(program().into()),
        folder,
    };
    let number = |name: &str| std::env::var(name).ok().and_then(|text| text.parse().ok());
    let mut random = Random(number("FUZZ_SEED").unwrap_or(0xc0de_5eed_1234));
    let mut languages = LANGUAGES.to_vec();
    if std::env::var_os("NODE_PATH").is_some() {
        languages.push(("nodejs/Axios", "s.cjs", &["node"]));
    }
    let mut results: BTreeMap<(&str, String), usize> = BTreeMap::new();
    let mut wrong = Vec::new();
    for _ in 0..number("FUZZ_COUNT").unwrap_or(40) {
        let parts = lab.folder.0.join("parts");
        std::fs::create_dir(&parts).unwrap();
        let path = format!("/{}?{}={}", random.text(4), random.text(2), random.text(4));
        let url = lab.recorder.server.url(&path);
        let request = random.request(&url, &parts);
        for &(id, file, run) in &languages {
            let result = match lab
                .both(variant(id).unwrap(), (file, run), &url, &request)
                .await
            {
                _ if matches!(request.body, Body::File(_)) => "the user puts the file in".into(),
                Err(Nothing::Refused(why)) => why.to_owned(),
                Ok((expected, _, _)) | Err(Nothing::Sent(expected, _))
                    if cannot_send(id, &expected).is_some() =>
                {
                    cannot_send(id, &expected).unwrap().to_owned()
                }
                Err(Nothing::Sent(_, story)) if story.contains("invalid URL escape") => {
                    "Go refuses a % without two digits".to_owned()
                }
                Err(Nothing::Sent(_, story)) => {
                    wrong.push(format!("{id} sends nothing: {story}"));
                    "WRONG".to_owned()
                }
                Ok((expected, got, story)) => {
                    let (expected, got) = (comparable(id, *expected), comparable(id, *got));
                    if expected == got {
                        "equal".to_owned()
                    } else {
                        wrong.push(format!("{id}\n{expected:?}\n{got:?}\n{story}"));
                        "WRONG".to_owned()
                    }
                }
            };
            *results.entry((id, result)).or_default() += 1;
        }
        std::fs::remove_dir_all(&parts).unwrap();
    }
    println!("{results:#?}");
    assert!(
        wrong.is_empty(),
        "{} differences\n{}",
        wrong.len(),
        wrong[..wrong.len().min(6)].join("\n-----\n")
    );
}

/// What a language has no way to say.
fn cannot_send(id: &str, request: &Seen) -> Option<&'static str> {
    let has_body = !matches!(&request.body, Content::Bytes(bytes) if bytes.is_empty());
    if id == "javascript/Fetch" && ["GET", "HEAD"].contains(&request.method.as_str()) && has_body {
        return Some("fetch refuses GET and HEAD with a body");
    }
    if let Content::Parts(parts) = &request.body {
        let is_file = |line: &String| line.contains("; filename=");
        if id == "javascript/Fetch" && parts.iter().any(|(head, _)| head.iter().any(is_file)) {
            return Some("the user puts the file in");
        }
    }
    let empty_agent = ("user-agent".to_owned(), String::new());
    if id == "go/Native" && request.headers.contains(&empty_agent) {
        return Some("Go leaves out an empty User-Agent");
    }
    if id != "go/Native"
        && request
            .path
            .split('/')
            .any(|part| part == "." || part == "..")
    {
        return Some("a path with `/../`");
    }
    let mut percent = request.path.split('%').skip(1);
    let is_hex = |text: &str| text.len() > 1 && text.bytes().take(2).all(|b| b.is_ascii_hexdigit());
    let query = |(key, value): &(Vec<u8>, Vec<u8>)| key.contains(&b'%') || value.contains(&b'%');
    if id == "python/Requests"
        && (percent.any(|text| !is_hex(text)) || request.query.iter().any(query))
    {
        return Some("requests changes a % without two digits");
    }
    let odd = |b: u8| !(b.is_ascii_alphanumeric() || b".:-".contains(&b));
    let mut headers = request.headers.iter();
    if id == "go/Native" && headers.any(|(name, value)| name == "host" && value.bytes().any(odd)) {
        return Some("Go cleans the Host header");
    }
    let headers = &request.headers;
    if id == "nodejs/Axios" && headers.iter().any(|(name, _)| name == "constructor") {
        return Some("Axios leaves out a header named constructor");
    }
    if id != "php/cURL" && request.headers.iter().any(|(_, value)| !value.is_ascii()) {
        return Some("a header that is not ASCII");
    }
    None
}

/// `1.0` and `1` are the same number in JavaScript.
fn whole_numbers(json: &mut Value) {
    match json {
        Value::Array(items) => items.iter_mut().for_each(whole_numbers),
        Value::Object(fields) => fields.values_mut().for_each(whole_numbers),
        Value::Number(number) => {
            let whole = number
                .as_f64()
                .filter(|n| number.is_f64() && n.fract() == 0.0);
            if let Some(whole) = whole.filter(|n| n.abs() < 1e15) {
                *json = json!(whole as i64);
            }
        }
        _ => {}
    }
}

/// Takes out what a language does in its own way and what no snippet can change.
fn comparable(id: &str, mut seen: Seen) -> Seen {
    if id == "nodejs/Axios" && matches!(&seen.body, Content::Form(rows) if rows.is_empty()) {
        // Axios gives a type also to a body that is not there.
        seen.body = Content::Bytes(Vec::new());
        seen.headers.retain(|(name, _)| name != "content-type");
    }
    // Python and Go encode more characters than the application, and Python joins slashes.
    seen.path = String::from_utf8_lossy(&percent_decode(&seen.path)).into_owned();
    while id == "python/Requests" && seen.path.contains("//") {
        seen.path = seen.path.replace("//", "/");
    }
    let mut headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in seen.headers {
        let added =
            ["accept-language", "sec-fetch-mode", "host", "pragma"].contains(&name.as_str());
        if !(id == "javascript/Fetch" && added) {
            let values = value.split(',').map(|value| value.trim().to_owned());
            headers.entry(name).or_default().extend(values);
        }
    }
    let joined = |(name, mut values): (String, Vec<String>)| {
        values.sort();
        (name, values.join(","))
    };
    seen.headers = headers.into_iter().map(joined).collect();
    // JSON is written again: other spaces and escapes, but every value has to be the same.
    if let Content::Bytes(bytes) = &mut seen.body
        && let Ok(mut json) = serde_json::from_slice::<Value>(bytes)
    {
        if let Some(fields) = json.as_object_mut()
            && fields.get("variables") == Some(&json!({}))
        {
            fields.remove("variables");
        }
        if id == "nodejs/Axios"
            && let Some(Value::String(query)) = json.get_mut("query")
        {
            *query = query.trim().to_owned();
        }
        whole_numbers(&mut json);
        *bytes = json.to_string().into_bytes();
    }
    if let Content::Parts(parts) = &mut seen.body {
        for (head, value) in parts {
            if id == "javascript/Fetch" {
                let text = String::from_utf8_lossy(value).replace("\r\n", "\n");
                *value = text.replace('\r', "\n").into_bytes();
            }
            // fetch writes every line break as CR LF, and Go puts a \\ before a \\.
            for line in head.iter_mut() {
                *line = line.replace("%0D%0A", "%0D").replace("%0A", "%0D");
                while id == "go/Native" && line.contains("\\\\") {
                    *line = line.replace("\\\\", "\\");
                }
            }
            // No way to give the type of a text field, or in Go the type of a file.
            let is_file = head.iter().any(|line| line.contains("; filename="));
            if matches!(
                (id, is_file),
                ("javascript/Fetch", _) | ("php/cURL", false) | ("go/Native", true)
            ) {
                head.retain(|line| !line.starts_with("Content-Type"));
            }
        }
    }
    seen
}

/// The libraries of these snippets are not here, but their compilers find what ends a string
/// too early or can't be read. There is no compiler for C# on this computer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs php and javac: cargo test -p script-host --test snippets_languages -- --ignored --nocapture"]
async fn snippets_can_be_read_by_the_compiler() {
    let folder = Folder::new("snippets-compile");
    let engine = Engine::new(folder.0.join("bodies"));
    let snippets = Snippets::new(program().into());
    let number = |name: &str| std::env::var(name).ok().and_then(|text| text.parse().ok());
    let mut random = Random(number("FUZZ_SEED").unwrap_or(0xc0de_5eed_1234));
    let mut options = SnippetOptions::default();
    options.set("includeBoilerplate", OptionValue::Switch(true));
    let mut made = [0; 3];
    for _ in 0..number("FUZZ_COUNT").unwrap_or(40) {
        let parts = folder.0.join("parts");
        std::fs::create_dir(&parts).unwrap();
        let path = format!("/{}?{}={}", random.text(4), random.text(2), random.text(4));
        let url = format!("http://127.0.0.1:1{path}");
        let request = random.request(&url, &parts);
        let input = for_snippet(&engine, &url, &request).await;
        std::fs::remove_dir_all(&parts).unwrap();
        for (i, (id, file, run)) in [
            ("php/Guzzle", "s.php", ["php", "-l"]),
            ("java/OkHttp", "Main.java", ["javac", "-proc:none"]),
            ("java/Unirest", "Main.java", ["javac", "-proc:none"]),
        ]
        .into_iter()
        .enumerate()
        {
            let answer = snippets.ask(variant(id).unwrap(), &options, input.clone());
            let text = match answer.await {
                Ok(snippet) => snippet.text,
                Err(SnippetError::Unsupported(_)) => continue,
                Err(error) => panic!("{id}: {error}"),
            };
            std::fs::write(folder.0.join(file), &text).unwrap();
            let mut command = tokio::process::Command::new(run[0]);
            command.arg(run[1]).arg(file).current_dir(&folder.0);
            let output = command.output().await.expect(run[0]);
            let story = String::from_utf8_lossy(&output.stderr);
            // javac looks for the libraries only when it could read the whole file.
            let missing = ["does not exist", "cannot find symbol"];
            let mut errors = story.lines().filter(|line| line.contains("error:"));
            let fine = output.status.success()
                || id != "php/Guzzle"
                    && errors.all(|line| missing.iter().any(|text| line.contains(text)));
            assert!(fine, "{id}\n{text}\n{story}");
            made[i] += 1;
        }
    }
    println!("{made:?}");
    assert!(made.iter().all(|count| *count > 0));
}
