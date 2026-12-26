//! Broken and hostile messages of the script process, for everything that reads them. They start as
//! valid messages of every kind, because random bytes only reach the first check.

use crate::backend::{
    BoxFuture, Hide, ScriptBackend, ScriptCookie, ScriptResponse, SubError, SubRequest,
};
use crate::event::{LogEntry, ScriptError};
use crate::limits::Limits;
use crate::request::{Draft, remove_files};
use crate::sandbox::{self, Message, Room};
use crate::scopes::{ChangeList, ScriptScopes, VariableAction, VariableTable};
use api_core::json;
use api_script_proto::{Kind, flatted, frame, msg};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RUN: &str = "run-1";

struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % n.max(1)
    }

    fn pick<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.below(list.len())]
    }
}

#[derive(Default)]
struct Jar(Mutex<Vec<ScriptCookie>>);

impl ScriptBackend for Jar {
    fn send(&self, _: SubRequest) -> BoxFuture<Result<ScriptResponse, SubError>> {
        unreachable!()
    }
    fn allows_cookies(&self, host: &str) -> bool {
        host == "main.test"
    }
    fn cookies(&self) -> Vec<ScriptCookie> {
        self.0.lock().unwrap().clone()
    }
    fn cookies_for(&self, _: &str) -> Option<Vec<ScriptCookie>> {
        None
    }
    fn put_cookie(&self, cookie: ScriptCookie) -> bool {
        let is_fine = self.allows_cookies(&cookie.domain);
        if is_fine {
            let mut jar = self.0.lock().unwrap();
            jar.truncate(20);
            jar.push(cookie);
        }
        is_fine
    }
    fn remove_cookie(&self, _: &str, _: &str, _: &str) {}
    fn secret(&self, _: &str) -> Option<String> {
        None
    }
    fn hide(&self, _: Vec<String>) -> Hide {
        Arc::new(|text, _| text.to_owned())
    }
}

/// Any value, with the names and texts that mean something to a reader.
fn value(numbers: &mut Numbers, depth: usize) -> Value {
    const WORDS: &[&str] = &[
        "",
        "a",
        "0",
        "-1",
        "main.test",
        "other.test",
        "/",
        "/etc/passwd",
        "file",
        "formdata",
        "raw",
        "urlencoded",
        "strict",
        "2030-01-01T00:00:00.000Z",
        "Infinity",
        "\u{0}\u{1b}[2J",
        "\u{fffd}",
        "\u{1f600}",
        "{{a}}",
        "$secret",
        "http://main.test/x?a=1#b",
        "[[\"1\"],\"x\"]",
        "[[\"5\"],\"x\"]",
        "[{\"a\":\"0\"}]",
        "undefined",
        "NaN",
    ];
    const NAMES: &[&str] = &[
        "name",
        "message",
        "passed",
        "skipped",
        "error",
        "index",
        "mutations",
        "compacted",
        "stream",
        "return",
        "nextRequest",
        "visualizer",
        "html",
        "data",
        "environment",
        "globals",
        "collectionVariables",
        "_variables",
        "request",
        "url",
        "body",
        "auth",
        "header",
        "method",
        "mode",
        "raw",
        "file",
        "src",
        "formdata",
        "type",
        "key",
        "value",
        "host",
        "path",
        "query",
        "domain",
        "expires",
        "maxAge",
        "sameSite",
        "secure",
        "hostOnly",
        "$secret",
        "secret",
        "line",
        "column",
        "disabled",
        "__proto__",
        "certificate",
        "proxy",
    ];
    match numbers.below(if depth == 0 { 7 } else { 13 }) {
        0 => Value::Null,
        1 => json!(numbers.below(2) == 0),
        2 => json!(numbers.below(300)),
        3 => json!([-1.5, 1e308, -0.0, 4e15][numbers.below(4)]),
        4..=6 => json!(numbers.pick(WORDS)),
        7..=9 => (0..numbers.below(5))
            .map(|_| value(numbers, depth - 1))
            .collect(),
        _ => (0..numbers.below(7))
            .map(|_| ((*numbers.pick(NAMES)).to_owned(), value(numbers, depth - 1)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
    }
}

fn message(numbers: &mut Numbers) -> Value {
    let mut any = || value(numbers, 4);
    let (a, b, c, d) = (any(), any(), any(), any());
    let valid = [
        json!(["execution.assertion.run-1", a, [{ "name": b, "index": 0, "passed": true, "skipped": c, "error": d }]]),
        json!(["execution.error.run-1", a, { "type": "Error", "name": b, "message": c }, { "line": 3, "column": d }]),
        json!(["execution.skipRequest.run-1", a]),
        json!(["execution.request.run-1", a, "run-1", 7, { "url": b, "method": "POST", "header": c, "body": d }]),
        json!(["execution.cookies.run-1", 5, "store", "putCookie", [{ "key": "k", "value": b, "domain": "main.test", "path": "/", "expires": c, "sameSite": d }]]),
        json!(["execution.cookies.run-1", 5, "store", "updateCookie", [a, { "key": b, "value": "v", "domain": "main.test", "path": c, "creation": d }]]),
        json!([
            "execution.cookies.run-1",
            "id",
            "store",
            "findCookies",
            ["main.test", b, c]
        ]),
        json!(["execution.vault.run-1", a, b, c]),
        json!(["execution.result.run-1", a, {
            "environment": { "mutations": { "compacted": { "a": ["a", b], "b": c }, "stream": [["c", d], ["d"], ["e", 1, { "secret": true }]] } },
            "request": { "url": b, "body": { "mode": "formdata", "formdata": [{ "key": "f", "type": "file", "src": c }] }, "header": d, "auth": b, "method": "PUT" },
            "return": { "nextRequest": c, "visualizer": { "html": "<b>", "data": d } },
        }]),
        json!(["execution.result.run-1", a, { "globals": b, "_variables": c, "request": d, "return": b }]),
        json!([
            "execution.console",
            a,
            "warn",
            "[[\"1\",{\"a\":\"2\"}],\"x\",[\"1\"]]"
        ]),
        json!(["execution.console", a, "log", b]),
    ];
    numbers.pick(&valid).clone()
}

/// Changes some bytes, but mostly keeps the form.
fn spoil(numbers: &mut Numbers, bytes: &mut Vec<u8>) {
    const PIECES: &[&[u8]] = &[
        b"\"0\"",
        b"\"1\"",
        b"\"2\"",
        b"\"99999999999999999999\"",
        b"\"-1\"",
        b"\"01\"",
        b"[",
        b"]",
        b"{",
        b"}",
        b",",
        b":",
        b"\"",
        b"\\",
        b"\\u",
        b"\\ud800",
        b"\\udc00",
        b"null",
        b"1e999",
        b"-",
        b"\xff",
        b"\xf0\x9f",
        b"\0",
        b"\"__proto__\":",
        b"\"$secret\":",
        b" ",
        b"\n",
    ];
    for _ in 0..numbers.below(6) {
        if bytes.is_empty() {
            return;
        }
        let at = numbers.below(bytes.len());
        let end = (at + numbers.below(12)).min(bytes.len());
        match numbers.below(5) {
            0 => bytes[at] = u8::try_from(numbers.below(256)).unwrap(),
            1 => drop(bytes.drain(at..end)),
            2 => {
                let copy = bytes[at..end].to_vec();
                let to = numbers.below(bytes.len());
                bytes.splice(to..to, copy);
            }
            3 => drop(bytes.splice(at..end, numbers.pick(PIECES).iter().copied())),
            // Another place of the list instead of this one: loops and things used twice.
            _ => {
                let digit = bytes[at..].iter().position(u8::is_ascii_digit);
                if let Some(digit) = digit {
                    bytes[at + digit] = b'0' + u8::try_from(numbers.below(10)).unwrap();
                }
            }
        }
    }
}

/// What the application does with a message. Returns whether it was one.
fn take(bytes: &[u8], jar: &Jar) -> bool {
    let limits = Limits::default();
    let mut room = Room::new(&limits);
    let no_change: Hide = Arc::new(|text, _| text.to_owned());
    if let Some((level, text)) = sandbox::read_log(bytes) {
        let entry = LogEntry::new(level, text, &no_change);
        let (shown, unfolds) = (entry.text.len(), entry.can_unfold());
        assert!(shown <= crate::LOG_TEXT_LIMIT + 8, "{shown}");
        assert!(unfolds || entry.values().len() <= 1);
        let _ = format!("{entry:?}");
        return true;
    }
    let Ok(message) = sandbox::read(bytes, RUN, &mut room) else {
        return false;
    };
    match message {
        Message::Tests(tests) => {
            assert!(
                tests
                    .iter()
                    .all(|test| test.name.len() <= crate::TEST_NAME_LIMIT + 4)
            );
        }
        Message::Error(ScriptError { name, message, .. }) => {
            assert!(name.len() + message.len() <= 200 << 10);
        }
        Message::Request(_, request) => {
            if let Some(mut tree) = sandbox::tree(&request) {
                remove_files(&mut tree);
                // A second look finds nothing.
                assert!(!remove_files(&mut tree), "{request}");
            }
        }
        Message::Cookies(_, store) => {
            if let Ok(answer) = store.run(jar) {
                assert!(json::parse(&answer).is_ok(), "{answer}");
            }
            for cookie in jar.cookies() {
                assert_eq!(cookie.domain, "main.test");
                let line = [&cookie.name, &cookie.value, &cookie.path];
                assert!(
                    !line
                        .iter()
                        .any(|part| part.contains(|c: char| c.is_ascii_control()))
                );
            }
        }
        Message::Result(done) => {
            let mut scopes = ScriptScopes::new(
                Some(VariableTable::default()),
                None,
                VariableTable::default(),
            );
            let mut list = ChangeList::default();
            for change in scopes.apply(done.changes) {
                list.add(change);
            }
            for change in list.into_list() {
                if let VariableAction::Set { value, .. } = change.action {
                    assert!(json::parse(value.json()).is_ok(), "{}", value.json());
                }
            }
            scopes.to_vars();
            scopes.secrets();
            let mut text = String::from("{");
            scopes.push_json(&mut text);
            let item = r#"{"name":"r","request":{"url":"http://main.test/","method":"GET","body":{"mode":"file","file":{"src":"/chosen"}},"auth":{"type":"bearer","bearer":[{"key":"token","value":{"$secret":"s1"}}]}}}"#;
            let mut draft = Draft::new(json::parse(item).unwrap());
            if let Some(changes) = done.request {
                draft.apply(changes);
                let text = json::to_string(draft.item());
                assert!(
                    !files(draft.item()).iter().any(|src| src != "/chosen"),
                    "{text}"
                );
                draft.script_json(jar);
                draft.finish();
            }
        }
        Message::Skip | Message::NotSupported(..) | Message::Other => {}
    }
    true
}

/// Every place of a file that the engine would read.
fn files(item: &json::Value) -> Vec<String> {
    let body = item.get("request").and_then(|request| request.get("body"));
    let part = |name: &str| body.and_then(|body| body.get(name));
    let src = |value: Option<&json::Value>| match value {
        Some(json::Value::Array(list)) => list
            .iter()
            .filter_map(|v| Some(v.as_str()?.to_owned()))
            .collect(),
        Some(value) => value
            .as_str()
            .map(ToOwned::to_owned)
            .into_iter()
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let mut out = src(part("file").and_then(|file| file.get("src")));
    for row in part("formdata")
        .and_then(json::Value::as_array)
        .unwrap_or_default()
    {
        out.extend(src(row.get("src")));
    }
    out
}

/// `SCRIPT_FUZZ_SECS` makes it longer.
#[test]
fn broken_messages_are_only_refused() {
    let secs = std::env::var("SCRIPT_FUZZ_SECS").map_or(2, |text| text.parse().unwrap());
    let end = Instant::now() + Duration::from_secs(secs);
    let jar = Jar::default();
    let (mut seed, mut read, mut longest) = (0_u64, 0_u64, Duration::ZERO);
    while Instant::now() < end {
        seed += 1;
        let mut numbers = Numbers(seed);
        let mut bytes = flatted::stringify(&message(&mut numbers)).into_bytes();
        spoil(&mut numbers, &mut bytes);
        let start = Instant::now();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            read += u64::from(take(&bytes, &jar));
        }));
        assert!(
            result.is_ok(),
            "seed {seed}: {}",
            String::from_utf8_lossy(&bytes)
        );
        longest = longest.max(start.elapsed());
        let _ = serde_json::from_slice::<msg::Fault>(&bytes);
        // The same bytes as the stream of the process itself.
        let mut stream = Vec::new();
        frame::write_frame(&mut stream, Kind::Event, &bytes).unwrap();
        spoil(&mut numbers, &mut stream);
        let mut stream = stream.as_slice();
        while frame::read_frame(&mut stream, |_| 1 << 20).is_ok() {}
    }
    println!("READ {seed} messages, {read} were valid, the longest took {longest:?}");
    assert!(read * 4 > seed, "too few were valid");
}
