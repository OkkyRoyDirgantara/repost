//! From format 2.0 to 2.1, compared with postman-collection-transformer 4.1.14 (Apache-2.0).
//!
//! The fixtures were made by `gen-v2-auth.cjs` and `gen-v2-documents.cjs` in
//! `tools/fixtures/transfer`.

use api_core::json::{self, Object, Value};

use crate::{collection, differences, parse, v2_0};

/// Attributes that the transformer loses in a request. It has no direct way from 2.0 to 2.1, and
/// format 1 has a fixed list of attributes for each type. We keep them.
const LOST: [(&str, &str); 4] = [
    ("hawk", "includePayloadHash"),
    ("jwt", "secret"),
    ("oauth1", "disableHeaderEncoding"),
    ("oauth2", "authRequestParams"),
];

/// Converts one authorization in one of the four places.
fn converted(place: &str, auth: &Value) -> Value {
    let auth = json::to_string(auth);
    let text = match place {
        "collection" => v2_0(&format!(r#""auth":{auth},"#), "[]"),
        "folder" => v2_0("", &format!(r#"[{{"auth":{auth},"item":[]}}]"#)),
        "request" => v2_0("", &format!(r#"[{{"request":{{"auth":{auth}}}}}]"#)),
        _ => v2_0(
            "",
            &format!(
                r#"[{{"request":{{}},"response":[{{"originalRequest":{{"auth":{auth}}}}}]}}]"#
            ),
        ),
    };
    let doc = collection(&text).into_doc();
    let item = || doc.get("item").unwrap().as_array().unwrap()[0].clone();
    let auth = match place {
        "collection" => doc.get("auth").cloned(),
        "folder" => item().get("auth").cloned(),
        "request" => item().get("request").unwrap().get("auth").cloned(),
        _ => {
            let example = item().get("response").unwrap().as_array().unwrap()[0].clone();
            example.get("originalRequest").unwrap().get("auth").cloned()
        }
    };
    auth.unwrap()
}

fn text<'a>(owner: &'a Value, key: &str) -> Option<&'a str> {
    owner.get(key).and_then(Value::as_str)
}

/// What the rule of the data model says: each object of attributes becomes a list in the same
/// order, and nothing else changes.
fn by_the_rule(auth: &Value) -> Value {
    let Some(members) = auth.as_object() else {
        return auth.clone();
    };
    let list = |attributes: &Object| {
        let row = |(key, value): &(json::JsonString, Value)| {
            let kind = match value {
                Value::String(_) => "string",
                Value::Number(_) => "number",
                Value::Bool(_) => "boolean",
                _ => "any",
            };
            parse(&format!(
                r#"{{"key":"{}","value":{},"type":"{kind}"}}"#,
                key.to_string_lossy(),
                json::to_string(value)
            ))
        };
        Value::Array(attributes.iter().map(row).collect())
    };
    let mut out = Object::new();
    for (key, value) in members.iter() {
        let value = value.as_object().map_or_else(|| value.clone(), list);
        out.push(key.clone(), value);
    }
    Value::Object(out)
}

/// Checks one pair and returns whether both gave the same.
fn assert_explained(pair: &Value) -> bool {
    let place = text(pair, "place").unwrap();
    let (from, theirs) = (pair.get("from").unwrap(), pair.get("to").unwrap());
    let ours = converted(place, from);
    let what = json::to_string(pair);
    assert_eq!(
        json::to_string(&ours),
        json::to_string(&by_the_rule(from)),
        "{what}"
    );
    if ours == *theirs {
        return true;
    }

    let in_request = matches!(place, "request" | "example");
    let kind = text(&ours, "type").unwrap_or_default();
    if theirs.is_null() {
        // "No Auth" and an authorization without a type become the same as "Inherit auth from
        // parent", and format 1 has no place for a type it does not know.
        assert!(
            matches!(kind, "" | "noauth") || (in_request && kind == "unknownauth"),
            "{what}"
        );
        return false;
    }
    assert_eq!(text(theirs, "type"), Some(kind), "{what}");
    let empty = Vec::new();
    let rows = |auth: &Value| -> Vec<Value> {
        auth.get(kind)
            .and_then(Value::as_array)
            .unwrap_or(&empty)
            .to_vec()
    };
    let (ours, theirs) = (rows(&ours), rows(theirs));
    let find = |rows: &[Value], key: &str| {
        rows.iter()
            .find(|row| text(row, "key") == Some(key))
            .cloned()
    };
    let mut order = Vec::new();
    for row in &theirs {
        let key = text(row, "key").unwrap();
        // A line for every attribute that the type can have. Without a value it says nothing.
        let Some(value) = row.get("value") else {
            assert!(in_request, "{what}");
            continue;
        };
        // An attribute that format 1 added.
        if key == "showPassword" && find(&ours, key).is_none() {
            assert!(in_request && value.as_bool() == Some(false), "{what}");
            continue;
        }
        // The name in very old files. Nothing reads it any more, and a time that is written in
        // a file is of no use, so it stays as it is.
        let key = match find(&ours, "timeStamp") {
            Some(_) if key == "timestamp" => "timeStamp",
            _ => key,
        };
        let own = find(&ours, key).unwrap_or_else(|| panic!("{key} is missing: {what}"));
        assert_eq!(
            (own.get("value"), own.get("type")),
            (row.get("value"), row.get("type")),
            "{what}"
        );
        order.push(key.to_owned());
    }
    let mut kept = Vec::new();
    for row in &ours {
        let key = text(row, "key").unwrap();
        if find(&theirs, key).is_some() || key == "timeStamp" {
            kept.push(key.to_owned());
        } else {
            assert!(
                in_request && LOST.contains(&(kind, key)),
                "{key} is only here: {what}"
            );
        }
    }
    // Format 1 also has a fixed order for the attributes of a request.
    if in_request {
        order.sort();
        kept.sort();
    }
    assert_eq!(order, kept, "{what}");
    false
}

#[test]
fn every_difference_to_the_transformer_has_a_reason() {
    let pairs = parse(include_str!("../fixtures/transfer/v2_auth.json"));
    let pairs = pairs.as_array().unwrap();
    let same = pairs.iter().filter(|pair| assert_explained(pair)).count();
    assert_eq!((pairs.len(), same), (96, 42));
}

/// The same for the authorizations of 182 real files. Their licences differ, so the pairs are
/// not in the repository.
#[test]
#[ignore = "node tools/fixtures/transfer/gen-v2-auth.cjs NPM_FOLDER /tmp/pairs.json spikes/u5-store/corpus spikes/u1-isolation/survey/corpus && TRANSFER_V2_PAIRS=/tmp/pairs.json cargo test -p api-formats --test transfer -- --ignored transformer_on_real_files"]
fn transformer_on_real_files() {
    let path = std::env::var("TRANSFER_V2_PAIRS").expect("TRANSFER_V2_PAIRS");
    let pairs = parse(&std::fs::read_to_string(path).unwrap());
    let pairs = pairs.as_array().unwrap();
    let same = pairs.iter().filter(|pair| assert_explained(pair)).count();
    println!(
        "{} different pairs, {same} equal, the others explained",
        pairs.len()
    );
    assert!(pairs.len() > 96);
}

/// Two things the transformer writes only in 2.1. An address is an object there, and we keep the
/// short form, which both formats allow. And it adds rows without a value for attributes that the
/// file never had.
fn without_what_only_theirs_has(ours: &Value, theirs: &mut Value) {
    if let (Some(short), Some(raw)) = (ours.as_str(), text(theirs, "raw")) {
        if short == raw {
            *theirs = ours.clone();
        }
        return;
    }
    if let Value::Array(rows) = theirs {
        let is_added = |row: &Value| {
            text(row, "type") == Some("any")
                && row.get("key").is_some()
                && row.as_object().unwrap().iter().count() == 2
        };
        rows.retain(|row| !is_added(row));
        for (theirs, ours) in rows.iter_mut().zip(ours.as_array().into_iter().flatten()) {
            without_what_only_theirs_has(ours, theirs);
        }
    } else if let Value::Object(members) = theirs {
        for (key, theirs) in members.values_mut() {
            if let Some(ours) = ours.get(&key.to_string_lossy()) {
                without_what_only_theirs_has(ours, theirs);
            }
        }
    }
}

/// The transformer writes both formats from the same document of version 1. What we make of its
/// 2.0 has to be its 2.1: as a whole, not only the authorizations.
fn assert_same_documents(lines: &str) -> usize {
    let mut count = 0;
    for (number, line) in lines.lines().enumerate() {
        let pair = parse(line);
        let ours = collection(&json::to_string(pair.get("v2_0").unwrap())).into_doc();
        let mut theirs = pair.get("v2_1").unwrap().clone();
        without_what_only_theirs_has(&ours, &mut theirs);
        let changed = differences(&ours, &theirs);
        assert!(changed.is_empty(), "line {}: {changed:?}", number + 1);
        count += 1;
    }
    count
}

#[test]
fn whole_documents_are_what_the_transformer_makes() {
    let lines = include_str!("../fixtures/transfer/v2_documents.jsonl");
    assert_eq!(assert_same_documents(lines), 1);
}

#[test]
#[ignore = "node tools/fixtures/transfer/gen-v2-documents.cjs NPM_FOLDER /tmp/pairs.jsonl spikes/u5-store/corpus spikes/u1-isolation/survey/corpus && TRANSFER_V2_DOCUMENTS=/tmp/pairs.jsonl cargo test --release -p api-formats --test transfer -- --ignored transformer_on_whole_files"]
fn transformer_on_whole_files() {
    let path = std::env::var("TRANSFER_V2_DOCUMENTS").expect("TRANSFER_V2_DOCUMENTS");
    let lines = std::fs::read_to_string(path).unwrap();
    println!("{} documents are the same", assert_same_documents(&lines));
}
