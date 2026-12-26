//! Random documents and damaged files: never a panic, and never a member that is gone without a
//! word.

use api_core::json::{self, Value};
use api_formats::export::{Choices, Export, ExportKind};
use api_formats::import::{Content, ImportError, Limits, from_bytes, from_text};
use api_formats::preview::SecretNames;
use proptest::prelude::*;

use crate::round_trip::through_the_store;
use crate::{differences, official_files, parse};

/// Calls everything that the application calls, and returns the document that is written when
/// nothing is left out.
fn use_everything(bytes: &[u8]) -> Option<(Value, Value)> {
    let limits = Limits {
        values: 100_000,
        ..Limits::default()
    };
    let import = match from_bytes(bytes, &limits) {
        Ok(import) => import,
        Err(error) => {
            assert!(!error.to_string().is_empty());
            if let ImportError::Json(_) | ImportError::Curl { .. } = error {
                let (line, column) = error.position().unwrap();
                assert!(line > 0 && column > 0);
            }
            return None;
        }
    };
    let _ = (import.label(), format!("{import:?}"), import.title().len());
    let secrets = SecretNames {
        environment: ["a".to_owned(), "baseUrl".to_owned()].into(),
        globals: ["b".to_owned()].into(),
    };
    let (kind, doc) = match import.content {
        Content::Collection(file) => {
            let preview = file.preview(&secrets);
            let _ = (
                preview.has_warnings(),
                preview.sends_secrets(),
                format!("{preview:?}"),
            );
            let _ = file.variables();
            (ExportKind::Collection, file.into_doc())
        }
        Content::Variables(file) => {
            let _ = file.counts();
            (ExportKind::from(file.scope()), file.into_value())
        }
        Content::Curl(request) => {
            let item = request.into_item("id").into_value();
            return Some((item.clone(), item));
        }
    };
    let export = || Export::new(kind, doc.clone(), &[true, false, true]);
    let _ = format!("{:?}", export());
    // The version without secrets is a file of its own, and nothing in it is a secret.
    let cleared = export().into_doc(Choices::default());
    let again = Export::new(kind, cleared.clone(), &[]);
    assert_eq!(
        again.check().secrets.total + again.check().secret_variables.total,
        0
    );
    assert_eq!(
        differences(&again.into_doc(Choices::default()), &cleared),
        Vec::<String>::new()
    );

    let everything = Choices {
        include_secret_variables: true,
        keep_found_secrets: true,
    };
    Some((doc.clone(), parse(&export().into_text(everything))))
}

fn assert_same(found: &Value, expected: &Value) -> Result<(), TestCaseError> {
    let mut changed = differences(found, expected);
    changed.retain(|path| path != "info.schema");
    prop_assert!(changed.is_empty(), "{:?}", changed);
    Ok(())
}

/// Names that mean something in one of the formats, so that random documents reach every part of
/// the code.
const KEYS: [&str; 62] = [
    "name",
    "item",
    "request",
    "response",
    "auth",
    "type",
    "basic",
    "bearer",
    "oauth2",
    "jwt",
    "hawk",
    "noauth",
    "key",
    "value",
    "url",
    "raw",
    "protocol",
    "host",
    "port",
    "path",
    "query",
    "variable",
    "header",
    "body",
    "mode",
    "urlencoded",
    "formdata",
    "file",
    "graphql",
    "src",
    "disabled",
    "enabled",
    "event",
    "script",
    "exec",
    "listen",
    "protocolProfileBehavior",
    "strictSSL",
    "proxy",
    "certificate",
    "passphrase",
    "originalRequest",
    "cookie",
    "method",
    "description",
    "content",
    "id",
    "password",
    "token",
    "accessToken",
    "accessTokenUrl",
    "clientSecret",
    "username",
    "tokenRequestParams",
    "options",
    "language",
    "variables",
    "contentType",
    "fileName",
    "info",
    "values",
    "schema",
];
const TEXTS: [&str; 44] = [
    "",
    "a",
    "b",
    "{{a}}",
    "{{b}}",
    "{{baseUrl}}/x",
    "{{",
    "}}",
    "{{a",
    "b}}",
    "{{{{a}}}}",
    "https://a.test/:id?x={{a}}#h",
    "https://{{a}}@b.test",
    "basic",
    "bearer",
    "oauth2",
    "noauth",
    "hawk",
    "raw",
    "urlencoded",
    "formdata",
    "file",
    "graphql",
    "text",
    "secret",
    "string",
    "Authorization",
    "Set-Cookie",
    "Cookie",
    "Bearer abc",
    "Bearer {{a}}",
    "a=b; Path=/",
    "Authorization: x\r\nA: b\n c",
    "//Cookie: a=b",
    "GET",
    "test",
    "\u{202e}",
    "\n",
    "é",
    "日本",
    "😀",
    ":id",
    "password",
    "2.1",
];

/// A value with members that can be there twice, in any order.
fn any_value() -> impl Strategy<Value = String> {
    let text =
        prop::sample::select(TEXTS.to_vec()).prop_map(|text| json::to_string(&Value::string(text)));
    let leaf = prop_oneof![
        6 => text,
        1 => prop::sample::select(vec!["null", "true", "false", "1E5", "-0", "1.0", "123456789012345678901234", "\"\\ud800\""]).prop_map(str::to_owned),
    ];
    leaf.prop_recursive(7, 120, 6, |inner| {
        prop_oneof![
            2 => prop::collection::vec(inner.clone(), 0..5).prop_map(|items| format!("[{}]", items.join(","))),
            5 => prop::collection::vec((prop::sample::select(KEYS.to_vec()), inner), 0..7).prop_map(|members| {
                let members: Vec<String> = members.iter().map(|(key, value)| format!("\"{key}\":{value}")).collect();
                format!("{{{}}}", members.join(","))
            }),
        ]
    })
}

/// Items with a structure that is accepted, and anything inside.
fn any_items() -> impl Strategy<Value = String> {
    let member = (prop::sample::select(KEYS.to_vec()), any_value()).prop_map(|(key, value)| {
        if key == "item" {
            "\"items\":0".to_owned()
        } else {
            format!("\"{key}\":{value}")
        }
    });
    let item = prop::collection::vec(member, 0..7)
        .prop_map(|members| format!("{{{}}}", members.join(",")))
        .boxed();
    let items = |item: BoxedStrategy<String>| {
        prop::collection::vec(item, 0..4).prop_map(|items| format!("[{}]", items.join(",")))
    };
    let folder =
        (item.clone(), items(item.clone()), any::<bool>()).prop_map(|(item, inside, first)| {
            let members = &item[1..item.len() - 1];
            let comma = if members.is_empty() { "" } else { "," };
            if first {
                format!("{{\"item\":{inside}{comma}{members}}}")
            } else {
                format!("{{{members}{comma}\"item\":{inside}}}")
            }
        });
    items(prop_oneof![item, folder].boxed())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1_500))]

    #[test]
    fn random_collections_keep_every_member(
        items in any_items(), auth in any_value(), variables in any_value(), other in any_value(), old in any::<bool>(),
    ) {
        let version = if old { "2.0.0" } else { "2.1.0" };
        let text = format!(
            r#"{{"auth":{auth},"variable":{variables},"info":{{"name":"C","schema":"https://schema.getpostman.com/json/collection/v{version}/collection.json"}},"item":{items},"x":{other},"event":{other}}}"#
        );
        let (doc, written) = use_everything(text.as_bytes()).expect("the structure is right");
        assert_same(&written, &doc)?;
        // Without the conversion the document is the text.
        if old {
            let changed = differences(&parse(&text), &doc);
            let is_allowed = |path: &String| path == "info.schema" || path.rsplit('.').nth(1).is_some_and(|parent| parent == "auth");
            prop_assert!(changed.iter().all(is_allowed), "{:?}", changed);
        } else {
            prop_assert_eq!(json::to_string(&doc), json::to_string(&parse(&text)));
        }
    }

    #[test]
    fn random_environments_keep_every_member(rows in prop::collection::vec(any_value(), 0..5), other in any_value()) {
        let text = format!(
            r#"{{"values":[{}],"x":{other},"_postman_variable_scope":"environment"}}"#,
            rows.join(",")
        );
        match use_everything(text.as_bytes()) {
            Some((doc, written)) => {
                prop_assert_eq!(json::to_string(&doc), json::to_string(&parse(&text)));
                assert_same(&written, &doc)?;
            }
            // A row has to be an object.
            None => prop_assert!(rows.iter().any(|row| parse(row).as_object().is_none())),
        }
    }

    #[test]
    fn random_documents_never_panic(text in any_value()) {
        let _ = use_everything(text.as_bytes());
    }

    #[test]
    fn random_text_never_panics(text in r#"(curl |\{|\}|\[|\]|"|:|,|\$kind|openapi|'|\\|\n| |-H |-d @|a|é|[\x00-\x7f]){0,40}"#) {
        let _ = use_everything(text.as_bytes());
        let _ = from_text(&text, &Limits::default());
    }

    #[test]
    fn random_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..200)) {
        let _ = use_everything(&bytes);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(60))]

    /// The same through the tables of the store.
    #[test]
    fn random_collections_survive_the_store(items in prop::collection::vec(any_items(), 1..12), variables in any_value()) {
        let docs: Vec<Value> = items
            .iter()
            .map(|items| crate::collection(&crate::v2_1(&format!("\"variable\":{variables},"), items)).into_doc())
            .collect();
        for (doc, back) in docs.iter().zip(through_the_store(docs.clone())) {
            prop_assert_eq!(json::to_string(&back), json::to_string(doc));
        }
    }
}

/// One change to a file, as it happens when a file is cut off, edited by hand or merged badly.
#[derive(Debug, Clone)]
enum Damage {
    Cut(prop::sample::Index),
    Remove(prop::sample::Index, usize),
    Set(prop::sample::Index, u8),
    Insert(prop::sample::Index, &'static str),
    Repeat(prop::sample::Index, usize),
}

fn any_damage() -> impl Strategy<Value = Damage> {
    let at = any::<prop::sample::Index>;
    prop_oneof![
        1 => at().prop_map(Damage::Cut),
        3 => (at(), 1..60usize).prop_map(|(at, length)| Damage::Remove(at, length)),
        3 => (at(), any::<u8>()).prop_map(|(at, byte)| Damage::Set(at, byte)),
        3 => (at(), prop::sample::select(vec!["null", "\"", "{", "}", "[]", ",", ":", "0", "\\", "\n", "{{", "\"item\":", "\"auth\":"])).prop_map(|(at, text)| Damage::Insert(at, text)),
        2 => (at(), 1..400usize).prop_map(|(at, length)| Damage::Repeat(at, length)),
    ]
}

fn damaged(mut bytes: Vec<u8>, damage: &[Damage]) -> Vec<u8> {
    for damage in damage {
        if bytes.is_empty() {
            break;
        }
        let length = bytes.len();
        match damage {
            Damage::Cut(at) => bytes.truncate(at.index(length)),
            Damage::Remove(at, count) => {
                let at = at.index(length);
                bytes.drain(at..(at + count).min(length));
            }
            Damage::Set(at, byte) => bytes[at.index(length)] = *byte,
            Damage::Insert(at, text) => {
                let at = at.index(length);
                bytes.splice(at..at, text.bytes());
            }
            Damage::Repeat(at, count) => {
                let at = at.index(length);
                let part = bytes[at..(at + count).min(length)].to_vec();
                bytes.splice(at..at, part);
            }
        }
    }
    bytes
}

/// A broken file is refused, or it is still a file and then everything in it is kept.
fn damage_files(files: &[Vec<u8>], cases: u32) -> usize {
    let config = ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let mut runner = proptest::test_runner::TestRunner::new(config);
    let accepted = std::cell::Cell::new(0);
    let strategy = (
        any::<prop::sample::Index>(),
        prop::collection::vec(any_damage(), 1..4),
    );
    let result = runner.run(&strategy, |(file, damage)| {
        let bytes = damaged(files[file.index(files.len())].clone(), &damage);
        if let Some((doc, written)) = use_everything(&bytes) {
            accepted.set(accepted.get() + 1);
            assert_same(&written, &doc)?;
            // What was read is what is in the bytes, apart from the conversion.
            let original = json::parse(&json::decode(&bytes).text).unwrap();
            if doc.get("info").is_some() && original.get("info").is_some() {
                let changed = differences(&original, &doc);
                let is_allowed = |path: &String| {
                    path == "info.schema" || path.rsplit('.').nth(1) == Some("auth")
                };
                prop_assert!(changed.iter().all(is_allowed), "{:?}", changed);
            }
        }
        Ok(())
    });
    result.unwrap();
    accepted.get()
}

#[test]
fn damaged_official_files_are_refused_or_kept_whole() {
    let small = |path: &std::path::PathBuf| std::fs::metadata(path).unwrap().len() < 30_000;
    let files: Vec<Vec<u8>> = official_files()
        .iter()
        .filter(|path| small(path))
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    let accepted = damage_files(&files, 4_000);
    assert!(accepted > 200, "only {accepted} were still files");
}

#[test]
#[ignore = "takes minutes: cargo test --release -p api-formats --test transfer -- --ignored damaged_real_files"]
fn damaged_real_files_are_refused_or_kept_whole() {
    let small = |path: &std::path::PathBuf| std::fs::metadata(path).unwrap().len() < 300_000;
    let files: Vec<Vec<u8>> = crate::corpus::files()
        .iter()
        .filter(|path| small(path))
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    let accepted = damage_files(&files, 60_000);
    println!(
        "{} files, 60000 damaged copies, {accepted} still accepted",
        files.len()
    );
}
