//! The service that keeps one process for the Code panel.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod lock_common;
mod snippets_common;

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use api_engine::http::Engine;
use api_engine::mask::{MASK, Masker};
use api_scripts::process::StartError;
use api_scripts::snippets::{
    HIDDEN, Login, LoginKind, OptionKind, OptionValue, Snippet, SnippetBody, SnippetError,
    SnippetOptions, SnippetPart, SnippetPartValue, SnippetRequest, Snippets, variant, variants,
};
use lock_common::Folder;
use snippets_common::program;
use snippets_common::wire::{Random, for_snippet};

/// The tests look at the processes that this one has started, so they run one after the other.
fn alone() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Our own `script-host` processes, also when they are dead but not cleaned up.
fn children() -> Vec<String> {
    let output = Command::new("/bin/ps")
        .args(["-axo", "ppid=,pid=,comm="])
        .output()
        .unwrap();
    let own = std::process::id().to_string();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .filter(|row| row[0] == own && !row[2].ends_with("ps"))
        .map(|row| row[1].to_owned())
        .collect()
}

fn wait_for_no_children(limit: Duration) -> Duration {
    let start = Instant::now();
    while !children().is_empty() {
        assert!(start.elapsed() < limit, "the process is still there");
        std::thread::sleep(Duration::from_millis(20));
    }
    start.elapsed()
}

fn signal(name: &str, pid: &str) {
    assert!(
        Command::new("/bin/kill")
            .args([name, pid])
            .status()
            .unwrap()
            .success()
    );
}

fn get(path: &str) -> SnippetRequest {
    SnippetRequest {
        method: "GET".into(),
        url: format!("https://example.com/{path}"),
        ..SnippetRequest::default()
    }
}

fn block_on<T>(answer: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(answer)
}

fn ask(snippets: &Snippets, id: &str, request: SnippetRequest) -> Result<Snippet, SnippetError> {
    block_on(snippets.ask(variant(id).unwrap(), &SnippetOptions::default(), request))
}

fn curl(snippets: &Snippets, path: &str) -> Result<String, SnippetError> {
    ask(snippets, "curl/cURL", get(path)).map(|snippet| snippet.text)
}

#[test]
fn the_newest_question_gets_the_answer() {
    let _turn = alone();
    let snippets = Snippets::new(program().into());
    // The test before may still be ending its process, but nothing starts before a question.
    wait_for_no_children(Duration::from_secs(2));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(children().len(), 0);
    let answers: Vec<_> = (0..50)
        .map(|i| {
            let options = SnippetOptions::default();
            snippets.ask(&variants()[i % 11], &options, get(&i.to_string()))
        })
        .collect();
    let mut answers: Vec<_> = answers.into_iter().map(block_on).collect();
    let last = answers.pop().unwrap().unwrap();
    assert!(last.text.contains("https://example.com/49"));
    let replaced = |answer: &Result<_, _>| matches!(answer, Err(SnippetError::Replaced));
    assert!(answers.iter().all(replaced), "{answers:?}");
    // One process for everything.
    assert_eq!(children().len(), 1);
    drop(snippets);
    wait_for_no_children(Duration::from_secs(1));
}

/// Quick changes of the language and the request: whatever order the answers are looked at,
/// only the newest question has one.
#[test]
fn an_old_answer_is_never_given() {
    let _turn = alone();
    let snippets = Snippets::new(program().into());
    let ask = |i: usize| {
        let variant = &variants()[i * 7 % 11];
        snippets.ask(variant, &SnippetOptions::default(), get(&format!("n{i}n")))
    };
    // Ready, but nobody has looked at it when the next question comes.
    block_on(ask(0)).unwrap();
    let old = ask(1);
    std::thread::sleep(Duration::from_secs(1));
    let new = ask(2);
    assert!(block_on(new).unwrap().text.contains("/n2n"));
    let old = block_on(old);
    assert!(matches!(old, Err(SnippetError::Replaced)), "{old:?}");

    let mut open = Vec::new();
    let mut given = 0;
    for i in 3..600 {
        let answer = ask(i);
        std::thread::sleep(Duration::from_millis(i as u64 * 7 % 13));
        open.push((i, answer));
        if i % 5 == 0 {
            for (asked, answer) in open.drain(..).rev() {
                match block_on(answer) {
                    Ok(snippet) if asked == i => {
                        assert!(snippet.text.contains(&format!("/n{i}n")));
                        given += 1;
                    }
                    Err(SnippetError::Replaced) if asked < i => {}
                    other => panic!("question {asked} of {i}: {other:?}"),
                }
            }
        }
    }
    assert_eq!(given, 119);
    assert_eq!(children().len(), 1);
}

/// The process does not answer. That must not hold up a newer question or the end.
#[test]
fn a_slow_question_is_given_up() {
    let _turn = alone();
    let snippets = Snippets::new(program().into());
    let options = SnippetOptions::default();
    let stuck = || {
        curl(&snippets, "a").unwrap();
        signal("-STOP", &children()[0]);
        let answer = snippets.ask(&variants()[0], &options, get("stuck"));
        std::thread::sleep(Duration::from_millis(100));
        answer
    };
    let replaced = |answer| matches!(block_on(answer), Err(SnippetError::Replaced));

    let old = stuck();
    let start = Instant::now();
    assert!(curl(&snippets, "b").unwrap().contains("/b"));
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(replaced(old));

    let old = stuck();
    snippets.rest();
    wait_for_no_children(Duration::from_secs(1));
    assert!(replaced(old));

    let old = stuck();
    drop(snippets);
    wait_for_no_children(Duration::from_secs(1));
    assert!(replaced(old));
}

#[test]
fn a_new_process_after_a_failure() {
    let _turn = alone();
    let snippets = Snippets::new(program().into());
    curl(&snippets, "a").unwrap();
    let first = children();

    // It ended while nobody asked: the question gets its answer all the same.
    signal("-KILL", &first[0]);
    assert_eq!(
        curl(&snippets, "b").unwrap(),
        "curl --location 'https://example.com/b'"
    );
    let second = children();
    assert_eq!(second.len(), 1);
    assert_ne!(first, second);

    // It does not answer, and does not even take the question when that is a large one.
    for size in [1, 900_000] {
        let stopped = children();
        signal("-STOP", &stopped[0]);
        let request = SnippetRequest {
            body: SnippetBody::Raw("x".repeat(size)),
            ..get("c")
        };
        let start = Instant::now();
        let slow = ask(&snippets, "curl/cURL", request);
        assert!(matches!(slow, Err(SnippetError::TooSlow)), "{slow:?}");
        let waited = start.elapsed().as_secs_f32();
        assert!((4.9..6.0).contains(&waited), "{waited} s");
        assert!(curl(&snippets, "d").is_ok());
        let new = children();
        assert!(new.len() == 1 && new != stopped);
    }

    // Told to rest, and used again.
    snippets.rest();
    wait_for_no_children(Duration::from_secs(1));
    assert!(curl(&snippets, "e").is_ok());
}

#[test]
fn ends_when_nobody_asks() {
    let _turn = alone();
    let snippets = Snippets::new(program().into());
    curl(&snippets, "a").unwrap();
    std::thread::sleep(Duration::from_secs(20));
    curl(&snippets, "b").unwrap();
    let waited = wait_for_no_children(Duration::from_secs(33));
    assert!(waited > Duration::from_secs(29), "{waited:?}");
    assert!(curl(&snippets, "c").is_ok());
}

#[test]
fn hidden_values_are_not_in_the_snippet() {
    let _turn = alone();
    assert_eq!(HIDDEN, MASK);
    let snippets = Snippets::new(program().into());
    let secret = "s3cret'value&x";
    // Every place is covered: nothing of this one is left, also not in its Debug output.
    let text = || secret.to_owned();
    let everywhere = |body| SnippetRequest {
        method: "GET".into(),
        url: text(),
        headers: vec![(text(), text())],
        body,
        login: Some(Login {
            kind: LoginKind::Digest,
            username: text(),
            password: text(),
            domain: text(),
        }),
    };
    let part = |value| SnippetPart {
        name: text(),
        value,
        content_type: Some(text()),
    };
    let bodies = |text: &dyn Fn() -> String, part: &dyn Fn(SnippetPartValue) -> SnippetPart| {
        [
            SnippetBody::Raw(text()),
            SnippetBody::UrlEncoded(vec![(text(), text())]),
            SnippetBody::File(text().into()),
            SnippetBody::FormData(vec![
                part(SnippetPartValue::Text(text())),
                part(SnippetPartValue::Files(vec![text().into()])),
            ]),
            SnippetBody::GraphQl {
                query: text(),
                operation_name: Some(text()),
                variables: Some(text()),
            },
        ]
    };
    let hidden_part = |value| SnippetPart {
        name: "-".into(),
        value,
        content_type: Some("-".into()),
    };
    let all_hidden = bodies(&|| "-".into(), &hidden_part);
    for (body, expected) in bodies(&text, &part).into_iter().zip(all_hidden) {
        let hidden = everywhere(body).hide(|text| text.replace(secret, "-"));
        let login = hidden.login.unwrap();
        assert!(hidden.body == expected && hidden.url == "-");
        assert!(hidden.headers == [("-".to_owned(), "-".to_owned())]);
        assert_eq!(
            [login.username, login.password, login.domain],
            ["-", "-", "-"]
        );
    }

    let request = SnippetRequest {
        method: "POST".into(),
        url: format!("https://u:{secret}@example.com/{secret}?token={secret}"),
        headers: vec![("Authorization".into(), format!("Bearer {secret}"))],
        body: SnippetBody::UrlEncoded(vec![("a".into(), secret.into())]),
        login: Some(Login {
            kind: LoginKind::Ntlm,
            username: "me".into(),
            password: secret.into(),
            domain: String::new(),
        }),
    };
    assert!(!format!("{request:?}").contains("s3cret"));
    let masker = Masker::new([secret]);
    for variant in variants() {
        let options = SnippetOptions::default();
        let hidden = request.clone().hide(|text| masker.text(text));
        let hidden = block_on(snippets.ask(variant, &options, hidden)).unwrap();
        assert!(!hidden.text.contains("s3cret"), "{}", hidden.text);
        assert!(
            hidden.has_hidden_values && !hidden.text.contains("%E2%80%A2"),
            "{}",
            hidden.text
        );
        assert!(!format!("{hidden:?}").contains("Bearer"));
        let shown = block_on(snippets.ask(variant, &options, request.clone())).unwrap();
        assert!(shown.text.contains("Bearer s3cret") && !shown.has_hidden_values);
        assert_eq!(shown.login_left_out, variant.id != "curl/cURL");
    }
}

#[test]
fn errors_say_what_is_wrong_and_no_values() {
    let _turn = alone();
    let snippets = Snippets::new("/nonexistent/script-host".into());
    let missing = curl(&snippets, "a");
    assert!(
        matches!(missing, Err(SnippetError::Start(StartError::Io(_)))),
        "{missing:?}"
    );

    let snippets = Snippets::new(program().into());
    let large = |size: usize| SnippetRequest {
        body: SnippetBody::Raw("'".repeat(size)),
        ..get("a")
    };
    let too_large = ask(&snippets, "curl/cURL", large(SnippetRequest::MAX_BYTES));
    assert!(matches!(too_large, Err(SnippetError::TooLarge)));
    // The largest one still fits into the limits of the process.
    for variant in variants() {
        let request = large(SnippetRequest::MAX_BYTES - 1000);
        let start = Instant::now();
        let answer = ask(&snippets, variant.id, request).map(|snippet| snippet.text.len());
        assert!(answer.is_ok(), "{}: {answer:?}", variant.id);
        println!("{} with 1 MB: {:?}", variant.id, start.elapsed());
    }
    // JSON is read and written again, and a long number is looked for in all of it.
    let item = "{\"a\\n'\": [1.5, true, \"\\u0027é\"]},";
    for end in ["1]", "1234567890123456789]"] {
        let json = format!("[{}{end}", item.repeat(1_000_000 / item.len()));
        let request = SnippetRequest {
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: SnippetBody::Raw(json),
            ..get("a")
        };
        for variant in variants() {
            let start = Instant::now();
            let answer = ask(&snippets, variant.id, request.clone());
            let text = answer.map(|snippet| snippet.text).unwrap();
            assert!(text.contains(end.trim_end_matches(']')), "{}", variant.id);
            println!("{} with 1 MB of JSON: {:?}", variant.id, start.elapsed());
        }
    }
    let error = ask(
        &snippets,
        "curl/cURL",
        SnippetRequest {
            method: "s3cret'".into(),
            ..get("a")
        },
    );
    let error = error.unwrap_err();
    assert!(!format!("{error} {error:?}").contains("s3cret"));
}

/// Random requests with random options in every language: always a snippet or a reason, and a
/// hidden value is always reported. `FUZZ_SECONDS` and `FUZZ_SEED` change the run.
#[test]
fn every_language_has_an_answer() {
    let _turn = alone();
    let folder = Folder::new("snippets-every");
    let engine = Engine::new(folder.0.join("bodies"));
    let snippets = Snippets::new(program().into());
    let number = |name: &str| std::env::var(name).ok().and_then(|text| text.parse().ok());
    let mut random = Random(number("FUZZ_SEED").unwrap_or(0x5eed_0000_cafe));
    let end = Instant::now() + Duration::from_secs(number("FUZZ_SECONDS").unwrap_or(4));
    let (mut made, mut slowest) = (0, Duration::ZERO);
    let mut refused: BTreeMap<&str, usize> = BTreeMap::new();
    while Instant::now() < end {
        let path = format!("/{}?{}={}", random.text(4), random.text(2), random.text(4));
        let url = format!("http://127.0.0.1:1{path}");
        let parts = folder.0.join("parts");
        std::fs::create_dir(&parts).unwrap();
        let request = random.request(&url, &parts);
        let request = block_on(for_snippet(&engine, &url, &request));
        std::fs::remove_dir_all(&parts).unwrap();
        for variant in variants() {
            let mut options = SnippetOptions::default();
            for option in variant.options {
                options.set(option.id, random_value(&mut random, &option.kind));
            }
            // A long value of the request is a secret, or none is.
            let secret = random.below(2) == 0;
            let names: Vec<String> = request.headers.iter().map(|row| row.0.clone()).collect();
            let is_long =
                |text: &str| text.chars().count() > 3 && !names.contains(&text.to_owned());
            let hide = |text: &str| match secret && is_long(text) {
                true => HIDDEN.to_owned(),
                false => text.to_owned(),
            };
            let request = request.clone().hide(hide);
            // The request itself hides its values.
            let shown = format!("{} {:?} {:?}", request.method, request.url, request.headers);
            let start = Instant::now();
            match block_on(snippets.ask(variant, &options, request.clone())) {
                Ok(snippet) => {
                    made += 1;
                    let expected = holds_hidden(&request) && !snippet.login_left_out;
                    assert!(
                        snippet.has_hidden_values || !expected,
                        "{}\n{shown}\n{}",
                        variant.id,
                        snippet.text
                    );
                }
                Err(SnippetError::Unsupported(why)) => *refused.entry(why).or_default() += 1,
                Err(error) => panic!("{}: {error}\n{shown}", variant.id),
            }
            slowest = slowest.max(start.elapsed());
        }
    }
    println!("{made} snippets, slowest {slowest:?}, refused {refused:#?}");
    assert!(made > refused.values().sum::<usize>());
}

fn random_value(random: &mut Random, kind: &OptionKind) -> OptionValue {
    match kind {
        OptionKind::Switch { .. } => OptionValue::Switch(random.below(2) == 0),
        OptionKind::Number { max, .. } => OptionValue::Number([0, 1, 7, *max][random.below(4)]),
        OptionKind::Choice { values, .. } => {
            let value = &values[random.below(values.len())];
            OptionValue::Choice(value.to_string())
        }
    }
}

/// Only the places that every language writes down.
fn holds_hidden(request: &SnippetRequest) -> bool {
    let has = |text: &str| text.contains(HIDDEN);
    request.url.split('#').next().is_some_and(has)
        || request.headers.iter().any(|(_, value)| has(value))
        || match &request.body {
            SnippetBody::Raw(text) => has(text),
            SnippetBody::UrlEncoded(rows) => rows.iter().any(|(key, value)| has(key) || has(value)),
            SnippetBody::FormData(parts) => parts.iter().any(|part| {
                has(&part.name) || matches!(&part.value, SnippetPartValue::Text(text) if has(text))
            }),
            SnippetBody::GraphQl { query, .. } => has(query),
            _ => false,
        }
}

#[test]
fn curl_keeps_a_login_or_says_why_not() {
    let _turn = alone();
    let snippets = Snippets::new(program().into());
    let with = |username: &str, password: &str, body: SnippetBody| {
        let request = SnippetRequest {
            body,
            login: Some(Login {
                kind: LoginKind::Digest,
                username: username.into(),
                password: password.into(),
                domain: "do".into(),
            }),
            ..get("a")
        };
        ask(&snippets, "curl/cURL", request)
    };
    let text = with(" me ", " p:'w ", SnippetBody::None).unwrap().text;
    assert!(
        text.starts_with("curl --digest --user 'do\\ me : p:'\\''w ' "),
        "{text}"
    );
    let query = SnippetBody::GraphQl {
        query: "a".into(),
        operation_name: None,
        variables: Some("\0".into()),
    };
    for refused in [
        with("a:b", "c", SnippetBody::None),
        with("a", "\0", SnippetBody::None),
        with("a", "b", SnippetBody::File("/a\0b".into())),
        with("a", "b", SnippetBody::Raw("\0".into())),
        with("a", "b", query),
    ] {
        assert!(
            matches!(refused, Err(SnippetError::Unsupported(_))),
            "{refused:?}"
        );
    }
}
