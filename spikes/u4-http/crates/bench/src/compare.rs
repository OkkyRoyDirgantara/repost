//! Sends the same requests with `postman-runtime` and with the engine, and compares the bytes
//! that arrive at a recording server.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;
use std::time::SystemTime;

use engine_http::cookie::Site;
use engine_http::{Engine, Outcome};
use serde_json::{Value, json};
use testkit::recorder::{Recorded, Recorder, Reply};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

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
            brotli::BrotliCompress(
                &mut input,
                &mut out,
                &brotli::enc::BrotliEncoderParams::default(),
            )
            .map(|_| out)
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

#[derive(Debug, PartialEq)]
struct Result {
    requests: Vec<String>,
    status: Option<u64>,
    body: String,
    cookies: Vec<String>,
    failed: bool,
}

/// Known difference: the engine leaves login and fragment out of the Referer. For random cases
/// the difference is removed here, so that other differences in the same case are still found.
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

/// Random parts become equal, and the Postman-Token line goes away (difference 1 in 6.3).
fn normal(recorded: &Recorded) -> String {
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

fn latin1(data: &[u8]) -> String {
    data.iter().map(|b| char::from(*b)).collect()
}

fn visible(text: &str) -> String {
    text.escape_debug()
        .to_string()
        .replace("\\r\\n", "\n      ")
        .replace("\\\"", "\"")
}

pub async fn run(folder: &Path, file: &str, only: Option<&str>) {
    let read = std::fs::read_to_string(folder.join(file)).expect("case file");
    let (a, b) = (Recorder::start().await, Recorder::start().await);
    let (port_a, port_b) = (a.server.addr.port(), b.server.addr.port());
    let files = folder.join("files").canonicalize().expect("files");
    // Not in git, because Windows can't check out such a name.
    std::fs::write(files.join("quote\"d.txt"), "q").expect("attachment");
    let read = read
        .replace("{A}", &format!("http://127.0.0.1:{port_a}"))
        .replace("{B}", &format!("http://127.0.0.1:{port_b}"))
        .replace("{HOST_A}", &format!("127.0.0.1:{port_a}"))
        .replace("{HOST_B}", &format!("127.0.0.1:{port_b}"))
        .replace("{PORT_A}", &port_a.to_string())
        .replace("{FILES}", files.to_str().expect("path"));
    let random = file.starts_with("fuzz");
    let cases: Vec<Value> = serde_json::from_str(&read).expect("json");

    let mut node = Command::new("node")
        .arg(folder.join("run.mjs"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("node");
    let mut to_node = node.stdin.take().expect("stdin");
    let mut from_node = BufReader::new(node.stdout.take().expect("stdout")).lines();

    let scratch = std::env::temp_dir().join("u4-compare");
    std::fs::create_dir_all(&scratch).expect("folder");
    let (mut same, mut known, mut new) = (0, Vec::new(), Vec::new());
    let mut stale = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap_or_default();
        if only.is_some_and(|o| !name.contains(o)) {
            continue;
        }
        let mut case = case.clone();
        if let Some(proxy) = case["proxy"].as_object_mut() {
            proxy.insert("host".into(), json!("127.0.0.1"));
            proxy.insert("port".into(), json!(port_a));
        }
        let script = || {
            let replies: Vec<&Value> = case["replies"].as_array().into_iter().flatten().collect();
            a.script.replies(replies.iter().map(|r| reply(r)));
            b.script.replies([]);
        };
        let take = || {
            let list = [a.script.take(), b.script.take()].concat();
            list.iter()
                .map(normal)
                .map(|text| {
                    if random {
                        without_referer_secrets(text)
                    } else {
                        text
                    }
                })
                .collect::<Vec<_>>()
        };

        script();
        to_node
            .write_all(format!("{case}\n").as_bytes())
            .await
            .expect("node");
        let line = from_node.next_line().await.expect("node").expect("line");
        let answer: Value = serde_json::from_str(&line).expect("json");
        let theirs = Result {
            requests: take(),
            status: answer["status"].as_u64(),
            body: answer["body"].as_str().unwrap_or_default().to_string(),
            cookies: answer["cookies"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| c.as_str().unwrap_or_default().to_string())
                .collect(),
            failed: !answer["error"].is_null(),
        };

        script();
        let engine = Engine::new(scratch.clone());
        for entry in case["jar"].as_array().into_iter().flatten() {
            let site = Site {
                host: "127.0.0.1",
                path: "/",
                secure: false,
            };
            let cookie = entry["cookie"].as_str().unwrap_or_default();
            engine.cookies().store(cookie, site, SystemTime::now());
        }
        let request = crate::case::request(&case);
        let (out, _events) = mpsc::channel(100);
        let summary = engine.send(&request, &out, &CancellationToken::new()).await;
        let head = summary.exchanges.last().and_then(|e| e.response.clone());
        let error = match &summary.outcome {
            Outcome::Completed => None,
            other => Some(format!("{other:?}")),
        };
        let mut cookies: Vec<String> = engine
            .cookies()
            .iter()
            .map(|c| {
                format!(
                    "{}|{}|{}|{}={}",
                    c.domain, c.host_only, c.path, c.name, c.value
                )
            })
            .collect();
        cookies.sort();
        let ours = Result {
            requests: take(),
            status: head
                .filter(|_| error.is_none())
                .map(|h| u64::from(h.status)),
            body: summary
                .body
                .read_all()
                .expect("body")
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            cookies,
            failed: error.is_some(),
        };

        let tag = case["known"].as_str();
        if ours == theirs {
            same += 1;
            if tag.is_some() {
                stale.push(name.to_string());
            }
            continue;
        }
        let mut report = format!("## {name}\n");
        let count = ours.requests.len().max(theirs.requests.len());
        for i in 0..count {
            let (x, y) = (theirs.requests.get(i), ours.requests.get(i));
            if x != y {
                let show = |r: Option<&String>| r.map_or("(nothing)".into(), |r| visible(r));
                let _ = writeln!(report, "   request {i}, postman:\n      {}", show(x));
                let _ = writeln!(report, "   request {i}, engine:\n      {}", show(y));
            }
        }
        if (theirs.status, &theirs.body, theirs.failed) != (ours.status, &ours.body, ours.failed) {
            let _ = writeln!(
                report,
                "   result, postman: {:?} {} {}\n   result, engine:  {:?} {} {}",
                theirs.status,
                theirs.body,
                answer["error"],
                ours.status,
                ours.body,
                error.unwrap_or_default(),
            );
        }
        if theirs.cookies != ours.cookies {
            let _ = writeln!(
                report,
                "   cookies, postman: {:?}\n   cookies, engine:  {:?}",
                theirs.cookies, ours.cookies
            );
        }
        match tag {
            Some(tag) => known.push((tag.to_string(), report)),
            None => new.push(report),
        }
    }
    for report in new.iter().take(12) {
        println!("{report}");
    }
    if only.is_some() {
        for (_, report) in &known {
            println!("{report}");
        }
    }
    println!(
        "{} cases: {same} equal, {} with a known difference, {} with a new difference",
        same + known.len() + new.len(),
        known.len(),
        new.len()
    );
    let mut tags = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    for (tag, report) in &known {
        let name = report
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches("## ");
        tags.entry(tag).or_default().push(name);
    }
    for (tag, names) in tags {
        println!("  {tag}: {}", names.join("; "));
    }
    if !stale.is_empty() {
        println!("  marked as different, but equal: {stale:?}");
    }
}
