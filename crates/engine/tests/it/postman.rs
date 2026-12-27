//! The bytes on the wire, compared with recordings of `postman-runtime` 7.57.0.
//!
//! `tests/fixtures/postman/<name>.json` holds the cases, `<name>.expected.json` what Postman
//! sent and got for each of them. The default tests only read these files. To record them
//! again (needs Node and `npm ci` in `tools/reference`):
//!
//! ```text
//! cargo test -p api-engine --test it -- --ignored record_postman
//! ```
//!
//! A case with a `known` tag must differ from Postman, and every other case must be equal.
//! `differences.rs` says what each tag means.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use api_core::json;
use api_core::settings::{ProxyMode, SecretRef};
use api_engine::cookies::CookieUrl;
use api_engine::{Engine, ExecutionContext, SecretSource, SendOutcome};
use api_testkit::recorder::{Recorded, Recorder, Reply};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::folder;

/// Hand-made cases: `tools/reference/cases.mjs` for the requests that the application makes,
/// `items.mjs` for the shapes that an item of an imported file can have.
const FIXED: [&str; 2] = ["cases", "items"];
/// 1000 cases each from `tools/reference/fuzz.mjs`, with these seeds.
const RANDOM: [&str; 3] = ["fuzz-11", "fuzz-12", "fuzz-13"];

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/postman")
        .join(name)
}

/// What one side did with a case.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Seen {
    /// Head and body of each request, one char for each byte.
    pub requests: Vec<String>,
    pub status: Option<u64>,
    /// Hex.
    pub body: String,
    pub cookies: Vec<String>,
    pub failed: bool,
}

struct ProxyPassword(String);

impl SecretSource for ProxyPassword {
    fn secret(&self, _id: &str) -> Option<String> {
        Some(self.0.clone())
    }
}

/// One case sends a file with a quote in its name, which Windows does not allow.
fn can_run(case: &str) -> bool {
    cfg!(not(windows)) || case != "data file quote"
}

/// Two recording servers and the cases with their addresses filled in.
pub struct World {
    pub a: Recorder,
    pub b: Recorder,
}

impl World {
    pub async fn start() -> Self {
        Self {
            a: Recorder::start().await,
            b: Recorder::start().await,
        }
    }

    fn ports(&self) -> (u16, u16) {
        (self.a.server.addr.port(), self.b.server.addr.port())
    }

    pub fn cases(&self, file: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(fixture(&format!("{file}.json"))).expect("cases");
        self.cases_of(&text)
    }

    /// Cases from a text, with the addresses of the two servers filled in.
    pub fn cases_of(&self, text: &str) -> Vec<Value> {
        let (a, b) = self.ports();
        let files = api_testkit::files();
        let text = text
            .replace("{A}", &format!("http://127.0.0.1:{a}"))
            .replace("{B}", &format!("http://127.0.0.1:{b}"))
            .replace("{HOST_A}", &format!("127.0.0.1:{a}"))
            .replace("{HOST_B}", &format!("127.0.0.1:{b}"))
            .replace("{PORT_A}", &a.to_string())
            .replace("{FILES}", &files.to_str().expect("path").replace('\\', "/"));
        let mut cases: Vec<Value> = serde_json::from_str(&text).expect("json");
        cases.retain(|case| can_run(case["name"].as_str().unwrap_or_default()));
        for case in &mut cases {
            if let Some(proxy) = case["proxy"].as_object_mut() {
                proxy.insert("host".into(), json!("127.0.0.1"));
                proxy.insert("port".into(), json!(a));
            }
        }
        cases
    }

    pub fn script(&self, case: &Value) {
        let replies = case["replies"].as_array().into_iter().flatten();
        self.a.script.replies(replies.map(reply));
        self.b.script.replies([]);
    }

    /// What the servers recorded, with everything that changes from run to run made equal.
    pub fn take(&self) -> Vec<String> {
        let (a, b) = self.ports();
        let list = [self.a.script.take(), self.b.script.take()].concat();
        list.iter()
            .map(normal)
            .map(|text| {
                text.replace(&format!(":0{a}"), ":0{PORT_A}")
                    .replace(&format!(":{a}"), ":{PORT_A}")
                    .replace(&format!(":{b}"), ":{PORT_B}")
            })
            .collect()
    }

    /// Sends a case through the engine.
    pub async fn ours(&self, case: &Value) -> Seen {
        self.script(case);
        let engine = Engine::new(folder("postman"));
        for entry in case["jar"].as_array().into_iter().flatten() {
            let url = CookieUrl::new("http", "127.0.0.1", "/");
            let line = entry["cookie"].as_str().unwrap_or_default();
            let _ = engine.cookies().set(&url, line, now_ms());
        }
        let (out, mut events) = mpsc::channel(64);
        let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
        let summary = engine
            .send(context(case), out, CancellationToken::new())
            .await;
        drain.abort();
        let completed = summary.outcome == SendOutcome::Completed;
        let body = summary
            .body
            .as_ref()
            .map(|b| b.body.read_all().expect("body"));
        let mut cookies: Vec<String> = engine
            .cookies()
            .iter()
            .filter(|c| !c.is_expired(now_ms()))
            .map(|c| {
                let key = &c.key;
                let host_only = c.attributes.host_only;
                format!(
                    "{}|{host_only}|{}|{}={}",
                    key.domain, key.path, key.name, c.value
                )
            })
            .collect();
        cookies.sort();
        let user_agent = format!("User-Agent: {}/", api_core::app::APP_NAME);
        Seen {
            requests: self
                .take()
                .into_iter()
                .map(|text| postman_agent(&text, &user_agent))
                .collect(),
            status: summary
                .head
                .as_ref()
                .filter(|_| completed)
                .map(|h| u64::from(h.status)),
            body: body
                .unwrap_or_default()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            cookies,
            failed: !completed,
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Deliberate difference: our name is in `User-Agent`. The line is made equal here, so that
/// its place among the headers is still compared.
fn postman_agent(text: &str, ours: &str) -> String {
    let Some(start) = text.find(ours) else {
        return text.to_string();
    };
    let end = start + text[start..].find("\r\n").unwrap_or(0);
    format!(
        "{}User-Agent: PostmanRuntime/7.57.0{}",
        &text[..start],
        &text[end..]
    )
}

/// The request of a case as a collection item, the form that the application stores.
pub fn context(case: &Value) -> ExecutionContext {
    let item = json!({
        "name": case["name"],
        "request": {
            "method": case.get("method").cloned().unwrap_or(json!("GET")),
            "url": case["url"],
            "header": case.get("headers").cloned().unwrap_or(json!([])),
            "body": case["body"],
            "auth": case["auth"],
        },
        "protocolProfileBehavior": case["behavior"],
    });
    let item = json::parse(&item.to_string()).expect("item");
    let mut ctx = ExecutionContext::new(item);
    // As in the reference run.
    ctx.settings.request.timeout_ms = 5000;
    if let Some(proxy) = case["proxy"].as_object() {
        let settings = &mut ctx.settings.network.proxy;
        settings.mode = ProxyMode::Manual;
        settings.url = format!(
            "http://{}:{}",
            proxy["host"].as_str().unwrap_or_default(),
            proxy["port"]
        );
        if let Some(user) = proxy.get("username").and_then(Value::as_str) {
            settings.username = user.to_string();
            settings.password = Some(SecretRef("proxy".into()));
            let password = proxy["password"].as_str().unwrap_or_default();
            ctx.secrets = Arc::new(ProxyPassword(password.to_string()));
        }
    }
    ctx
}

fn packed(kind: &str, data: &[u8]) -> Vec<u8> {
    use flate2::Compression;
    let level = Compression::default();
    match kind.to_lowercase().as_str() {
        "gzip" | "x-gzip" => {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), level);
            e.write_all(data).and_then(|()| e.finish())
        }
        "deflate" => {
            let mut e = flate2::write::ZlibEncoder::new(Vec::new(), level);
            e.write_all(data).and_then(|()| e.finish())
        }
        "deflate-raw" => {
            let mut e = flate2::write::DeflateEncoder::new(Vec::new(), level);
            e.write_all(data).and_then(|()| e.finish())
        }
        "zstd" => zstd::encode_all(data, 1),
        "br" => {
            let mut out = Vec::new();
            let mut input = data;
            let params = brotli::enc::BrotliEncoderParams::default();
            brotli::BrotliCompress(&mut input, &mut out, &params).map(|_| out)
        }
        _ => Ok(data.to_vec()),
    }
    .expect("packed")
}

fn reply(value: &Value) -> Reply {
    let out = if let Some(wire) = value["wire"].as_str() {
        Reply::raw(wire)
    } else {
        let mut headers: Vec<(String, String)> = value["headers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|h| {
                let part = |i: usize| h[i].as_str().unwrap_or_default().to_string();
                (part(0), part(1))
            })
            .collect();
        let mut body = value["body"]
            .as_str()
            .unwrap_or_default()
            .as_bytes()
            .to_vec();
        if let Some(kind) = value["packed"].as_str() {
            body = packed(kind, &body);
            let label = kind.trim_end_matches("-raw").to_string();
            headers.push(("Content-Encoding".into(), label));
        }
        body.truncate(body.len() - value["cut"].as_u64().unwrap_or(0) as usize);
        let headers: Vec<(&str, &str)> = headers
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let status = value["status"].as_u64().unwrap_or(200) as u16;
        Reply::new(status, &headers, &body)
    };
    if value["close"].as_bool() == Some(true) {
        out.close()
    } else {
        out
    }
}

/// Random parts become equal, and the `Postman-Token` line goes away (deliberate difference).
fn normal(recorded: &Recorded) -> String {
    let latin1 = |data: &[u8]| -> String { data.iter().map(|b| char::from(*b)).collect() };
    let mut head = latin1(&recorded.head);
    let mut body = latin1(&recorded.body);
    if let Some(at) = head.find("boundary=----") {
        let boundary: String = head[at + 9..].chars().take_while(|c| *c != '\r').collect();
        head = head.replace(&boundary, &"B".repeat(boundary.len()));
        body = body.replace(&boundary, &"B".repeat(boundary.len()));
    }
    if let Some(at) = head.find("Postman-Token: ") {
        let end = at + head[at..].find("\r\n").unwrap_or(0) + 2;
        head.replace_range(at..end, "");
    }
    head + &body
}

/// Known difference: the engine leaves login and fragment out of `Referer`. For the random
/// cases it is removed on both sides, so that other differences in the same case are found.
fn without_referer_secrets(mut text: String) -> String {
    if let Some(at) = text.find("\r\nReferer: http://") {
        let start = at + 18;
        let end = start + text[start..].find("\r\n").unwrap_or(0);
        let value = text[start..end].split('#').next().unwrap_or_default();
        let host = value.find('/').unwrap_or(value.len());
        let login = value[..host].rfind('@').map_or(0, |i| i + 1);
        text = format!("{}{}{}", &text[..start], &value[login..], &text[end..]);
    }
    text
}

/// Changes the `Cookie` header of every request.
fn map_cookie_header(seen: &mut Seen, change: impl Fn(Vec<&str>) -> Vec<&str>) {
    for request in &mut seen.requests {
        let lower = request.to_ascii_lowercase();
        let Some(at) = lower.find("\r\ncookie: ") else {
            continue;
        };
        let start = at + 10;
        let end = start + request[start..].find("\r\n").unwrap_or(0);
        let kept = change(request[start..end].split("; ").collect());
        let line = if kept.is_empty() {
            String::new()
        } else {
            format!("\r\n{}{}", &request[at + 2..start], kept.join("; "))
        };
        *request = format!("{}{line}{}", &request[..at], &request[end..]);
    }
}

/// Moves the `Cookie` header behind the other headers.
fn cookie_header_last(request: &str) -> String {
    let Some((head, body)) = request.split_once("\r\n\r\n") else {
        return request.to_string();
    };
    let is_cookie = |line: &&str| line.to_ascii_lowercase().starts_with("cookie: ");
    let (cookies, others): (Vec<&str>, Vec<&str>) = head.split("\r\n").partition(is_cookie);
    format!("{}\r\n\r\n{body}", [others, cookies].concat().join("\r\n"))
}

/// The differences of the cookie jar that random cases run into. Returns the tag when the
/// two sides are equal once the difference is taken out.
///
/// - `empty-cookie`: a cookie without name and value is not stored (RFC 6265bis). Postman
///   stores it, sends an empty pair, and lets it replace an older cookie without a name.
/// - `cookie-again`: a cookie that was deleted, or that arrived already expired, and is set
///   again is the newest one. Postman keeps its old place in the order.
fn jar_difference(case: &Value, theirs: &Seen, ours: &Seen) -> Option<&'static str> {
    let replies = case["replies"].as_array().into_iter().flatten();
    let set = replies
        .flat_map(|r| r["headers"].as_array().into_iter().flatten())
        .filter(|h| {
            h[0].as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case("set-cookie"))
        })
        .filter_map(|h| h[1].as_str());
    let jar = case["jar"].as_array().into_iter().flatten();
    let lines: Vec<&str> = jar
        .filter_map(|j| j["cookie"].as_str())
        .chain(set)
        .collect();
    let pair = |line: &&str| {
        line.split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let has_empty = lines.iter().any(|l| matches!(pair(l).as_str(), "" | "="));
    let has_expired = lines
        .iter()
        .any(|l| l.contains("Max-Age=0") || l.contains("2015"));

    let (mut theirs, mut ours) = (theirs.clone(), ours.clone());
    if has_empty {
        theirs.cookies.retain(|cookie| !cookie.ends_with("|="));
        map_cookie_header(&mut theirs, |pairs| {
            pairs.into_iter().filter(|p| !p.is_empty()).collect()
        });
        if theirs == ours {
            return Some("empty-cookie");
        }
        let nameless = |c: &String| c.rsplit('|').next().is_some_and(|c| c.starts_with('='));
        for side in [&mut theirs, &mut ours] {
            side.cookies.retain(|c| !nameless(c));
            map_cookie_header(side, |pairs| {
                pairs.into_iter().filter(|p| p.contains('=')).collect()
            });
            // A side that had nothing to send at first has the header at another place after a
            // redirect.
            for request in &mut side.requests {
                *request = cookie_header_last(request);
            }
        }
        if theirs == ours {
            return Some("empty-cookie");
        }
    }
    if has_expired {
        for side in [&mut theirs, &mut ours] {
            map_cookie_header(side, |mut pairs| {
                pairs.sort_unstable();
                pairs
            });
        }
        if theirs == ours {
            return Some("cookie-again");
        }
    }
    None
}

pub fn expected(file: &str) -> BTreeMap<String, Seen> {
    let path = fixture(&format!("{file}.expected.json"));
    let text = std::fs::read_to_string(path).expect("recorded results");
    serde_json::from_str(&text).expect("json")
}

fn visible(text: &str) -> String {
    text.escape_debug()
        .to_string()
        .replace("\\r\\n", "\n      ")
        .replace("\\\"", "\"")
}

fn report(name: &str, theirs: &Seen, ours: &Seen) -> String {
    let mut out = format!("## {name}\n");
    let count = ours.requests.len().max(theirs.requests.len());
    for i in 0..count {
        let (x, y) = (theirs.requests.get(i), ours.requests.get(i));
        if x != y {
            let show = |r: Option<&String>| r.map_or("(nothing)".into(), |r| visible(r));
            out += &format!("   request {i}, postman:\n      {}\n", show(x));
            out += &format!("   request {i}, engine:\n      {}\n", show(y));
        }
    }
    let result = |s: &Seen| format!("{:?} {} failed={}", s.status, s.body, s.failed);
    if result(theirs) != result(ours) {
        out += &format!(
            "   result, postman: {}\n   result, engine:  {}\n",
            result(theirs),
            result(ours)
        );
    }
    if theirs.cookies != ours.cookies {
        out += &format!(
            "   cookies, postman: {:?}\n   cookies, engine:  {:?}\n",
            theirs.cookies, ours.cookies
        );
    }
    out
}

/// The tags of the cases that differ from Postman in a known way, and a report for each case
/// that differs in another way.
#[derive(Default)]
struct Verdict {
    tags: BTreeMap<String, Vec<String>>,
    wrong: Vec<String>,
}

impl Verdict {
    /// Looks at one case. `random` cases have no `known` tag of their own.
    fn judge(&mut self, case: &Value, mut theirs: Seen, mut ours: Seen, random: bool) {
        let name = case["name"].as_str().unwrap_or_default();
        if random {
            for side in [&mut theirs, &mut ours] {
                let requests = std::mem::take(&mut side.requests);
                side.requests = requests.into_iter().map(without_referer_secrets).collect();
            }
        }
        if random
            && ours != theirs
            && let Some(tag) = jar_difference(case, &theirs, &ours)
        {
            self.tags.entry(tag.into()).or_default().push(name.into());
            return;
        }
        let tags = &mut self.tags;
        match (ours == theirs, case["known"].as_str()) {
            (true, None) => {}
            (false, Some(tag)) => tags.entry(tag.into()).or_default().push(name.into()),
            (true, Some(tag)) => self
                .wrong
                .push(format!("## {name}\n   marked {tag}, but equal\n")),
            (false, None) => self.wrong.push(report(name, &theirs, &ours)),
        }
    }

    fn finish(self, what: &str, count: usize) -> BTreeMap<String, Vec<String>> {
        let different: usize = self.tags.values().map(Vec::len).sum();
        println!(
            "{what}: {count} cases, {different} with a known difference, {} wrong",
            self.wrong.len()
        );
        assert!(
            self.wrong.is_empty(),
            "{} cases of {what} are wrong:\n{}",
            self.wrong.len(),
            self.wrong.iter().take(8).cloned().collect::<String>()
        );
        self.tags
    }
}

/// Runs all cases of a file and returns the tags of the cases that differ from Postman.
async fn compare(file: &str) -> BTreeMap<String, Vec<String>> {
    let world = World::start().await;
    let mut recorded = expected(file);
    recorded.retain(|name, _| can_run(name));
    let random = file.starts_with("fuzz");
    let mut verdict = Verdict::default();
    let cases = world.cases(file);
    assert_eq!(cases.len(), recorded.len(), "record the cases again");
    for case in cases {
        let name = case["name"].as_str().unwrap_or_default();
        let theirs = recorded
            .get(name)
            .unwrap_or_else(|| panic!("{name}: not recorded"))
            .clone();
        let ours = world.ours(&case).await;
        verdict.judge(&case, theirs, ours, random);
    }
    verdict.finish(file, recorded.len())
}

#[tokio::test]
async fn fixed_cases_match_postman() {
    let tags = compare("cases").await;
    let names: Vec<&str> = tags.keys().map(String::as_str).collect();
    // The accepted differences of architecture 6.3 that a recording can show.
    assert_eq!(
        names,
        [
            "auth-header-origin",
            "auth-number-name",
            "broken-coding",
            "chunked-and-length",
            "cookie-again",
            "cookie-per-hop",
            "cut-body",
            "file-redirect",
            "form-data-escape",
            "header-case",
            "header-order",
            "header-utf8",
            "location-utf8",
            "more-codings",
            "raw-unicode-url",
            "referer-secrets",
            "typed-boundary",
        ]
    );
}

#[tokio::test]
async fn item_shapes_match_postman() {
    let tags = compare("items").await;
    let names: Vec<&str> = tags.keys().map(String::as_str).collect();
    // What the new ones mean is written in `items.mjs`.
    assert_eq!(
        names,
        [
            "auth-unknown",
            "disabled-headers",
            "header-case",
            "header-order",
            "location-utf8",
            "no-method",
            "no-value",
            "port-text",
            "raw-url",
            "referer-secrets",
            "typed-twice",
            "wrong-type",
        ]
    );
}

#[tokio::test]
async fn random_cases_match_postman() {
    for file in RANDOM {
        let tags = compare(file).await;
        let other = tags
            .keys()
            .find(|tag| !["cookie-again", "empty-cookie"].contains(&tag.as_str()));
        assert_eq!(other, None);
    }
}

/// `postman-runtime` in a Node process (`tools/reference/run.mjs`).
struct Reference {
    to_node: tokio::process::ChildStdin,
    from_node: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    _node: tokio::process::Child,
}

fn tools() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/reference")
}

impl Reference {
    fn start() -> Self {
        let mut node = tokio::process::Command::new("node")
            .arg(tools().join("run.mjs"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("node is needed to record");
        Self {
            to_node: node.stdin.take().expect("stdin"),
            from_node: BufReader::new(node.stdout.take().expect("stdout")).lines(),
            _node: node,
        }
    }

    /// Sends a case through Postman and returns what the servers of `world` recorded.
    async fn theirs(&mut self, world: &World, case: &Value) -> Seen {
        world.script(case);
        let line = format!("{case}\n");
        self.to_node.write_all(line.as_bytes()).await.expect("node");
        let line = self.from_node.next_line().await.expect("node");
        let line = line.expect("an answer of node; run `npm ci` in tools/reference");
        let answer: Value = serde_json::from_str(&line).expect("json");
        let texts = |list: &Value| -> Vec<String> {
            let items = list.as_array().into_iter().flatten();
            items
                .map(|c| c.as_str().unwrap_or_default().to_string())
                .collect()
        };
        Seen {
            requests: world.take(),
            status: answer["status"].as_u64(),
            body: answer["body"].as_str().unwrap_or_default().to_string(),
            cookies: texts(&answer["cookies"]),
            failed: !answer["error"].is_null(),
        }
    }
}

/// Runs the cases with `postman-runtime` and writes the `.expected.json` files.
/// `REPOST_RECORD=items` records only that file. All of them take six minutes.
#[tokio::test]
#[ignore = "needs Node and `npm ci` in crates/engine/tools/reference"]
async fn record_postman() {
    let mut reference = Reference::start();
    let world = World::start().await;
    let only = std::env::var("REPOST_RECORD").ok();
    let is_wanted = |file: &&str| only.as_ref().is_none_or(|only| only == file);
    for file in FIXED.into_iter().chain(RANDOM).filter(is_wanted) {
        let mut all = BTreeMap::new();
        for case in world.cases(file) {
            let seen = reference.theirs(&world, &case).await;
            all.insert(case["name"].as_str().unwrap_or_default().to_string(), seen);
        }
        let text = serde_json::to_string(&all).expect("json");
        std::fs::write(fixture(&format!("{file}.expected.json")), text).expect("write");
    }
}

/// Compares cases that are not stored: both sides run now. Nothing is written.
///
/// - `REPOST_SEEDS=21,22`: 1000 random cases for each seed, made by `tools/reference/fuzz.mjs`.
///   `REPOST_COUNT` changes the 1000.
/// - `REPOST_CASES=/path/cases.json`: the cases of a file, in the form of
///   `tests/fixtures/postman/cases.json`.
///
/// Without either it runs the seeds 1 to 3.
#[tokio::test]
#[ignore = "needs Node and `npm ci` in crates/engine/tools/reference"]
async fn fresh_cases_match_postman() {
    let mut sources: Vec<(String, String, bool)> = Vec::new();
    if let Ok(path) = std::env::var("REPOST_CASES") {
        let text = std::fs::read_to_string(&path).expect("cases file");
        sources.push((path, text, false));
    }
    let seeds = std::env::var("REPOST_SEEDS").ok();
    let seeds = match (&seeds, sources.is_empty()) {
        (Some(seeds), _) => seeds.as_str(),
        (None, true) => "1,2,3",
        (None, false) => "",
    };
    let count = std::env::var("REPOST_COUNT").unwrap_or_else(|_| "1000".into());
    for seed in seeds.split(',').filter(|seed| !seed.is_empty()) {
        let made = tokio::process::Command::new("node")
            .arg(tools().join("fuzz.mjs"))
            .args([count.as_str(), seed])
            .output()
            .await
            .expect("node is needed to make cases");
        assert!(made.status.success(), "fuzz.mjs failed");
        let text = String::from_utf8(made.stdout).expect("utf-8");
        sources.push((format!("seed {seed}"), text, true));
    }
    let mut reference = Reference::start();
    let world = World::start().await;
    let mut failures = Vec::new();
    for (what, text, random) in sources {
        let mut verdict = Verdict::default();
        let cases = world.cases_of(&text);
        for case in &cases {
            let theirs = reference.theirs(&world, case).await;
            let ours = world.ours(case).await;
            verdict.judge(case, theirs, ours, random);
        }
        let different: usize = verdict.tags.values().map(Vec::len).sum();
        println!(
            "{what}: {} cases, {different} with a known difference ({:?}), {} wrong",
            cases.len(),
            verdict.tags.keys().collect::<Vec<_>>(),
            verdict.wrong.len()
        );
        if random {
            let other = verdict
                .tags
                .keys()
                .find(|tag| !["cookie-again", "empty-cookie"].contains(&tag.as_str()));
            assert_eq!(other, None, "{what}");
        }
        failures.extend(verdict.wrong);
    }
    for failure in &failures {
        println!("{failure}");
    }
    assert!(
        failures.is_empty(),
        "{} cases differ from Postman, see above",
        failures.len()
    );
}

/// Prints both sides of every case with a known difference:
/// `cargo test -p api-engine --test it -- --ignored --nocapture show_known_differences`
#[tokio::test]
#[ignore = "prints a report, checks nothing"]
async fn show_known_differences() {
    let world = World::start().await;
    let recorded = expected("cases");
    for case in world.cases("cases") {
        let name = case["name"].as_str().unwrap_or_default();
        if let Some(tag) = case["known"].as_str() {
            let ours = world.ours(&case).await;
            println!("[{tag}] {}", report(name, &recorded[name], &ours));
        }
    }
}
