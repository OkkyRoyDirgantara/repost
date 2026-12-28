//! Random collections with scripts at every level, compared with what postman-runtime 7.57.0 did
//! with them. Some recordings are stored in `tools/script-tests/data/random`.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod script_common;

use api_engine::Engine;
use script_common::engine::Folder;
use script_common::golden::{self, Client, Compared};
use script_common::server::EchoServer;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Semaphore;

const WORDING: &str = "the engine words its own errors in another way than V8";
const NAMELESS: &str = "an object without a name was thrown: Postman shows nothing of it";
const REJECTED: &str = "a rejected promise: Postman puts the text of Node around the reason";
const TOKEN: &str = "only Postman sends Postman-Token";
const HEADER_BYTES: &str = "Node writes a header as UTF-8 or Latin-1, here it is always UTF-8";
const HEADER_REFUSED: &str = "Node sends no header with this letter or of this length";
const HEADER_ORDER: &str = "Node puts headers with one name together, here they stay as typed";
const FORM_TYPE: &str = "Postman does not tell scripts of the Content-Type that it adds to a form";
const AT_ONCE: &str = "the end of a request came before or after what the script did meanwhile";
const NOT_SENT: &str = "the headers of the application are only known for a request that was sent";
const SKIPPED: &str = "skipRequest ends the script, so nothing goes on with its open requests";

/// The error of V8 in the words of QuickJS.
fn in_other_words(text: &str) -> Option<String> {
    let of = |text: &str, of: &str| -> Option<String> {
        let name = text.strip_prefix("Cannot read properties of ")?;
        let name = name.strip_prefix(of)?.strip_prefix(" (reading '")?;
        let name = name.strip_suffix("')")?;
        Some(format!("cannot read property '{name}' of {of}"))
    };
    of(text, "undefined")
        .or_else(|| of(text, "null"))
        .or_else(|| {
            text.ends_with(" is not a function")
                .then(|| "not a function".to_owned())
        })
        .or_else(|| {
            let token = text
                .strip_suffix("\" is not valid JSON")?
                .strip_prefix('"')?;
            Some(format!("unexpected token: '{token}'"))
        })
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// Why this pair is no mistake. `None`: nobody knows.
fn pair(postman: &Value, ours: &Value) -> Option<&'static str> {
    let is_json = |text: &str| text.starts_with(['{', '[']);
    match (text(&postman[0]), text(&ours[0])) {
        ("log", "log") if postman[1] == ours[1] => {
            let (postman, ours) = (text(&postman[2]), text(&ours[2]));
            let without = postman.replace(r#"postman-token: "UUID", "#, "").replace(
                r#"{key: "Postman-Token", value: "UUID", system: true}, "#,
                "",
            );
            // `pm.request.headers.count()`
            let one_less = |text: &str| {
                let (name, rest) = text.split_once(" [")?;
                let (count, rest) = rest.split_once(',')?;
                let count = count.parse::<u32>().ok()?.checked_sub(1)?;
                Some(format!("{name} [{count},{rest}"))
            };
            if without == ours || one_less(postman).as_deref() == Some(ours) {
                return Some(TOKEN);
            }
            let form = "application/x-www-form-urlencoded";
            let ours = ours
                .replace(&format!("content-type: \"{form}\", "), "")
                .replace(
                    &format!("{{key: \"Content-Type\", value: \"{form}\", system: true}}, "),
                    "",
                );
            if without == ours {
                return Some(FORM_TYPE);
            }
            // Headers of the application, which come when the request goes out.
            let mut own = postman.split(", ").peekable();
            let mut left = Vec::new();
            while let Some(part) = own.next() {
                let is_header = part.contains("{key: ");
                let rest: Vec<&str> = match is_header {
                    true => std::iter::from_fn(|| own.next_if(|next| !next.contains("{key: ")))
                        .collect(),
                    false => Vec::new(),
                };
                let header = [vec![part], rest].concat().join(", ");
                if !header.trim_end_matches(']').ends_with("system: true}") {
                    left.push(header);
                }
            }
            (format!("{}]", left.join(", ")) == ours).then_some(NOT_SENT)
        }
        ("error", "error") => {
            let name = text(&postman[1]);
            let (postman, ours) = (text(&postman[2]), [text(&ours[1]), text(&ours[2])]);
            match name {
                "" => (postman.is_empty() && ours[0] == "Error" && is_json(ours[1]))
                    .then_some(NAMELESS),
                "UnhandledPromiseRejection" => {
                    let (_, reason) = postman.split_once("rejected with the reason \"")?;
                    let reason = reason.strip_suffix("\".")?;
                    let is_same = match reason {
                        "#<Object>" => ours == ["N", "m"] || is_json(ours[1]),
                        reason => ours == ["Error", reason],
                    };
                    is_same.then_some(REJECTED)
                }
                _ => (name == ours[0] && in_other_words(postman).as_deref() == Some(ours[1]))
                    .then_some(WORDING),
            }
        }
        ("test", "test") if postman[1] == ours[1] => (postman[2] == ours[2]
            && postman[3].is_null()
            && text(&postman[4]).is_empty()
            && ours[3] == "Error"
            && is_json(text(&ours[4])))
        .then_some(NAMELESS),
        ("request", "request") => {
            let error = text(&postman[3]);
            let is_refused = text(&ours[3]).starts_with("The value of header");
            (postman[1] == ours[1]
                && (postman[2] == ours[2] || is_refused)
                && (ours[3].is_number() || is_refused)
                && (error.starts_with("Invalid character in header content")
                    || ["write EPIPE", "read ECONNRESET", "socket hang up"].contains(&error)))
            .then_some(HEADER_REFUSED)
        }
        // What arrived at the server.
        ("", "") if postman.is_object() && ours.is_object() => {
            let mut read = postman.clone();
            for header in read["headers"].as_array_mut()? {
                // The recorder reads each byte as one letter.
                let bytes: Option<Vec<u8>> = text(&header[1])
                    .chars()
                    .map(|c| u8::try_from(u32::from(c)).ok())
                    .collect();
                if let Some(text) = bytes.and_then(|bytes| String::from_utf8(bytes).ok()) {
                    header[1] = text.into();
                }
            }
            if read == *ours {
                return Some(HEADER_BYTES);
            }
            let mut together = ours.clone();
            let list = together["headers"].as_array_mut()?;
            let mut left = std::mem::take(list);
            while let Some(first) = left.first().cloned() {
                let is_same = |header: &mut Value| header[0] == first[0];
                list.extend(left.extract_if(.., is_same));
            }
            (read == together).then_some(HEADER_ORDER)
        }
        _ => None,
    }
}

/// The reasons of a difference, or `None` when one item has none.
fn reasons(postman: &[Value], ours: &[Value], part: &str) -> Option<Vec<&'static str>> {
    match (part, postman, ours) {
        ("events", [late], []) if text(&late[0]) == "request" => {
            text(&late[2]).contains("/late").then(|| vec![SKIPPED])
        }
        ("arrived", [late], []) => text(&late["url"])
            .starts_with("/late")
            .then(|| vec![SKIPPED]),
        ("arrived", [], [sent]) => {
            let is_refused = |header: &Value| {
                let value = text(&header[1]);
                value.len() > 16_000 || value.chars().any(|c| c > '\u{ff}')
            };
            let headers = sent["headers"].as_array()?;
            headers.iter().any(is_refused).then(|| vec![HEADER_REFUSED])
        }
        _ if postman.len() == ours.len() => {
            let pairs = postman.iter().zip(ours).filter(|(p, o)| p != o);
            pairs.map(|(p, o)| pair(p, o)).collect()
        }
        _ => None,
    }
}

/// Takes out pairs of differences that are one item in two places of a send.
fn without_moved(differences: &mut Vec<Value>) -> usize {
    let count = |list: &Value| list.as_array().map_or(0, Vec::len);
    let mut moved = 0;
    let mut at = 0;
    while at < differences.len() {
        let of = differences[at].clone();
        let is_partner = |other: &Value| {
            other["send"] == of["send"]
                && other["part"] == "events"
                && other["ours"] == of["postman"]
                && other["postman"] == of["ours"]
        };
        let is_moved = count(&of["postman"]) + count(&of["ours"]) == 1;
        match differences[at + 1..].iter().position(is_partner) {
            Some(partner) if is_moved => {
                differences.remove(at + 1 + partner);
                differences.remove(at);
                moved += 1;
            }
            _ => at += 1,
        }
    }
    moved
}

async fn one(folder: &Path, name: &str) -> Compared {
    let server = EchoServer::start();
    let store = Folder::new();
    let client = Client::Engine(Engine::new(store.0.clone()));
    golden::differences_of(folder, name, &client, &server).await
}

async fn all(folder: &Path) -> BTreeMap<&'static str, usize> {
    api_engine::init();
    let mut names = golden::recordings_in(folder);
    names.sort_by_key(|name| (name.len(), name.clone()));
    assert!(!names.is_empty());
    let places = Arc::new(Semaphore::new(4));
    let mut running = tokio::task::JoinSet::new();
    for name in names {
        let (folder, places) = (folder.to_owned(), places.clone());
        running.spawn(async move {
            let _place = places.acquire_owned().await.unwrap();
            let done = one(&folder, &name).await;
            (name, done)
        });
    }
    let (mut sends, mut events) = (0, 0);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut open = Vec::new();
    let mut done = running.join_all().await;
    done.sort_by_key(|(name, _)| (name.len(), name.clone()));
    let count = done.len();
    for (name, mut compared) in done {
        sends += compared.sends;
        events += compared.events;
        let moved = without_moved(&mut compared.differences);
        if moved > 0 {
            *counts.entry(AT_ONCE).or_default() += moved;
        }
        for difference in compared.differences {
            let list = |side: &str| difference[side].as_array().unwrap().clone();
            let part = difference["part"].as_str().unwrap();
            match reasons(&list("postman"), &list("ours"), part) {
                Some(all) => {
                    for why in all {
                        *counts.entry(why).or_default() += 1;
                    }
                }
                None => open.push(format!("{name}: {difference}")),
            }
        }
    }
    println!(
        "RANDOM {count} collections, {sends} sends, {events} events, {counts:?}, {} open",
        open.len()
    );
    assert!(open.is_empty(), "{}", open.join("\n"));
    counts
}

#[tokio::test(flavor = "multi_thread")]
async fn stored_random_collections() {
    let counts = all(&golden::data("random")).await;
    // These were chosen so that their order does not depend on chance, but a busy computer can
    // still move one.
    let moved = counts.get(AT_ONCE).copied().unwrap_or_default();
    assert!(moved <= 2, "{counts:?}");
}

/// `node tools/script-tests/record.mjs --modules <work> --random 1-300 --data <folder>`, then
/// `SCRIPT_RANDOM=<folder> cargo test -p script-host --test script_random -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs new recordings in the folder SCRIPT_RANDOM"]
async fn new_random_collections() {
    all(Path::new(&std::env::var("SCRIPT_RANDOM").unwrap())).await;
}
