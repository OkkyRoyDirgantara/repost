//! The generators in `script-host` against the same package in Node. The answers of Node are
//! stored as hashes; `tools/script-assets/reference.mjs` makes them.
#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod snippets_common;

use api_scripts::snippets::{OptionKind, variant, variants};
use serde_json::{Map, Value, json};
use snippets_common::{Tool, data, hash};

#[derive(Default, Debug, PartialEq)]
struct Count {
    equal: usize,
    /// Changed by a patch on purpose, and equal to the patched package in Node.
    patched: usize,
    /// Node has no snippet either.
    errors: usize,
    different: usize,
}

impl Count {
    /// `expected` is `hash`, `!hash of an error` or `original/patched`.
    fn compare(&mut self, name: &str, expected: &str, got: &Result<String, String>) {
        let (original, ours) = expected.split_once('/').unwrap_or((expected, expected));
        match got {
            Err(_) if ours.starts_with('!') => self.errors += 1,
            Ok(text) if hash(text) == ours && ours == original => self.equal += 1,
            Ok(text) if hash(text) == ours => self.patched += 1,
            _ => {
                self.different += 1;
                if self.different < 6 {
                    println!("{name}: expected {expected}, got {got:.300?}");
                }
            }
        }
    }
}

/// The sets of options in the order of `reference.mjs`: none, the defaults, and then one change
/// at a time.
fn option_sets(list: &[Value]) -> Vec<Value> {
    let base: Map<String, Value> = list
        .iter()
        .map(|o| (o["id"].as_str().unwrap().to_owned(), o["default"].clone()))
        .collect();
    let mut sets = vec![Value::Null, Value::Object(base.clone())];
    for option in list {
        let others = match &option["default"] {
            Value::Bool(on) => vec![json!(!on)],
            Value::String(_) => option["availableOptions"].as_array().unwrap().clone(),
            _ => vec![json!(7)],
        };
        for value in others {
            let mut set = base.clone();
            set.insert(option["id"].as_str().unwrap().to_owned(), value);
            sets.push(Value::Object(set));
        }
    }
    sets
}

#[test]
fn the_5202_snippets_of_the_trial() {
    let examples: Map<String, Value> =
        serde_json::from_slice(&std::fs::read(data("examples.json")).unwrap()).unwrap();
    let answers = std::fs::read_to_string(data("answers.txt")).unwrap();
    let mut tool = Tool::start();
    let list = tool.call("list", json!([])).unwrap();
    let mut count = Count::default();
    let mut options = Vec::new();
    for line in answers.lines() {
        let (name, hashes) = line.split_once(": ").unwrap();
        let (id, name) = name.split_once(' ').unwrap();
        if name == "#options" {
            let entry = list
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["id"] == id)
                .unwrap();
            assert_eq!(
                hash(&entry["options"].to_string()),
                hashes,
                "options of {id}"
            );
            options = option_sets(entry["options"].as_array().unwrap());
            continue;
        }
        let hashes: Vec<&str> = hashes.split(' ').collect();
        assert_eq!(hashes.len(), options.len());
        for (set, expected) in options.iter().zip(hashes) {
            let got = tool.convert(id, &examples[name], set);
            count.compare(&format!("{id} {name} {set}"), expected, &got);
        }
    }
    println!("{count:?}");
    let expected = Count {
        equal: 4_792,
        patched: 410,
        errors: 0,
        different: 0,
    };
    assert_eq!(count, expected);
}

/// 18,997 snippets of 1,727 requests that people have published. The collections are not part
/// of this repository's sources, only of the survey folder.
#[test]
#[ignore = "needs the survey corpus: cargo test --release -p script-host --test snippets_answers -- --ignored --nocapture"]
fn the_requests_of_the_survey() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../spikes/u1-isolation/survey/corpus");
    let corpus = std::env::var_os("SURVEY_CORPUS").map_or(corpus, Into::into);
    let mut files: Vec<_> = std::fs::read_dir(corpus)
        .expect("the survey corpus")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    let mut tool = Tool::start();
    let list = tool.call("list", json!([])).unwrap();
    let generators: Vec<(String, Value)> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let sets = option_sets(entry["options"].as_array().unwrap());
            (entry["id"].as_str().unwrap().to_owned(), sets[1].clone())
        })
        .collect();

    let answers = std::fs::read_to_string(data("corpus.txt")).unwrap();
    let mut rows = answers.lines();
    let mut count = Count::default();
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        let Ok(document) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let mut found = Vec::new();
        requests(document.get("collection").unwrap_or(&document), &mut found);
        let take = found.len().min(6);
        for k in 0..take {
            let request = found[k * found.len() / take];
            let row = rows.next().expect("a row for each request");
            for ((id, options), expected) in generators.iter().zip(row.split(' ')) {
                let got = tool.convert(id, request, options);
                count.compare(&format!("{id} {}", file.display()), expected, &got);
            }
        }
    }
    assert_eq!(rows.next(), None);
    println!("{count:?}");
    let expected = Count {
        equal: 18_664,
        patched: 329,
        errors: 4,
        different: 0,
    };
    assert_eq!(count, expected);
}

/// Whether JavaScript takes the value as true.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(_) => true,
    }
}

fn requests<'a>(node: &'a Value, found: &mut Vec<&'a Value>) {
    for item in node
        .get("item")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if truthy(item.get("item")) {
            requests(item, found);
        } else if truthy(item.get("request")) {
            found.push(&item["request"]);
        }
    }
}

/// The list of the panel is written down in Rust. It must say what the generators say.
#[test]
fn the_list_of_the_panel() {
    let list = Tool::start().call("list", json!([])).unwrap();
    let list = list.as_array().unwrap();
    let ids: Vec<&str> = list
        .iter()
        .map(|entry| entry["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, variants().iter().map(|v| v.id).collect::<Vec<_>>());
    assert!(variant("postman-cli/Postman CLI").is_none());
    for (entry, variant) in list.iter().zip(variants()) {
        // Not shown, because their other values are not safe.
        let hidden = |option: &&Value| {
            let id = option["id"].as_str().unwrap();
            variant.id == "curl/cURL" && ["quoteType", "lineContinuationCharacter"].contains(&id)
        };
        let theirs: Vec<&Value> = entry["options"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| !hidden(o))
            .collect();
        assert_eq!(theirs.len(), variant.options.len(), "{}", variant.id);
        for (theirs, ours) in theirs.iter().zip(variant.options) {
            assert_eq!(theirs["id"], ours.id, "{}", variant.id);
            assert_eq!(theirs["name"], ours.name);
            assert_eq!(theirs["description"], ours.description);
            let (kind, default, values) = match &ours.kind {
                OptionKind::Switch { default } => ("boolean", json!(default), Value::Null),
                OptionKind::Number { default, .. } => {
                    ("positiveInteger", json!(default), Value::Null)
                }
                OptionKind::Choice { default, values } => ("enum", json!(default), json!(values)),
            };
            assert_eq!(theirs["type"], kind);
            assert_eq!(theirs["default"], default);
            assert_eq!(
                theirs.get("availableOptions").cloned().unwrap_or_default(),
                values
            );
        }
    }
}
