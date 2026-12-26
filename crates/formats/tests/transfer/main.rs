//! The files of Postman from the outside: what is read, what the dialogs show, and that nothing
//! gets lost on the way in and out.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod convert;
mod corpus;
mod curl;
mod damage;
mod edge_cases;
mod export;
mod folder;
mod import;
mod preview;
mod round_trip;
mod sending;
mod variables;

use std::path::{Path, PathBuf};

use api_core::json::{self, Value};
use api_formats::import::{
    CollectionFile, Content, Import, ImportError, Limits, from_bytes, from_text,
};
use api_formats::variables::VariableFile;

fn read(text: &str) -> Result<Import, ImportError> {
    from_text(text, &Limits::default())
}

fn collection(text: &str) -> CollectionFile {
    match read(text).unwrap().content {
        Content::Collection(file) => file,
        other => panic!("not a collection: {other:?}"),
    }
}

fn variables(text: &str) -> VariableFile {
    match read(text).unwrap().content {
        Content::Variables(file) => file,
        other => panic!("no variables: {other:?}"),
    }
}

/// A collection of format 2.1. `members` are more members of the file, each with a comma behind
/// it.
fn v2_1(members: &str, items: &str) -> String {
    format!(
        r#"{{{members}"info":{{"name":"C","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}},"item":{items}}}"#
    )
}

fn v2_0(members: &str, items: &str) -> String {
    v2_1(members, items).replace("/v2.1.0/", "/v2.0.0/")
}

fn parse(text: &str) -> Value {
    json::parse(text).unwrap()
}

/// Official files of Postman and of its tests (Apache-2.0).
fn official_files() -> Vec<PathBuf> {
    let files = json_files(&crate_dir().join("../store/tests/fixtures/official"));
    assert!(files.len() > 50, "only {} files", files.len());
    files
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn json_files(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|ending| ending == "json") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn read_file(path: &Path) -> Result<Import, ImportError> {
    from_bytes(&std::fs::read(path).unwrap(), &Limits::default())
}

/// The paths of all values that are not equal, in the form of `Place::path`.
fn differences(a: &Value, b: &Value) -> Vec<String> {
    fn compare(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
        match (a, b) {
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
                for (index, (a, b)) in a.iter().zip(b).enumerate() {
                    compare(a, b, &format!("{path}[{index}]"), out);
                }
            }
            (Value::Object(a), Value::Object(b))
                if a.iter()
                    .map(|(key, _)| key)
                    .eq(b.iter().map(|(key, _)| key)) =>
            {
                for ((key, a), (_, b)) in a.iter().zip(b.iter()) {
                    let dot = if path.is_empty() { "" } else { "." };
                    compare(a, b, &format!("{path}{dot}{}", key.to_string_lossy()), out);
                }
            }
            _ if a == b => {}
            _ => out.push(path.to_owned()),
        }
    }
    let mut out = Vec::new();
    compare(a, b, "", &mut out);
    out
}
