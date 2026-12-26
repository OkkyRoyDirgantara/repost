//! In, through the tables of the store, and out again.

use std::collections::BTreeSet;
use std::path::Path;

use api_core::json::{self, Value};
use api_formats::export::{Check, Choices, Export, ExportKind};
use api_formats::import::{CollectionVersion, Content, Import};
use api_store::secrets::{SealedSecret, SecretKey, Vault};
use api_store::{Trust, db};

use crate::{collection, differences, official_files, parse, read_file};

pub const EVERYTHING: Choices = Choices {
    include_secret_variables: true,
    keep_found_secrets: true,
};

/// Splits each document into rows, writes them, and joins them again with every secret opened.
pub fn through_the_store(docs: Vec<Value>) -> Vec<Value> {
    let folder = tempfile::tempdir().unwrap();
    let mut conn = db::open(folder.path()).unwrap();
    let vault = Vault::new("key-1", &SecretKey::random().unwrap());
    let tx = conn.transaction().unwrap();
    let workspace = api_store::collection::create_workspace(&tx, "Test").unwrap();
    let mut ids = Vec::new();
    for doc in docs {
        let rows = api_store::collection::split(doc, &|value| vault.seal(value)).unwrap();
        api_store::collection::insert(&tx, &workspace, &rows, Trust::Untrusted).unwrap();
        ids.push(rows.id);
    }
    tx.commit().unwrap();
    let open = |id: &str| Ok(vault.open(&SealedSecret::load(&conn, id)?)?);
    let export = |id: &String| api_store::collection::export(&conn, id, &open).unwrap();
    ids.iter().map(export).collect()
}

/// The text of the exported file, read again.
fn exported(kind: ExportKind, doc: Value, choices: Choices) -> Value {
    parse(&Export::new(kind, doc, &[]).into_text(choices))
}

fn assert_same(found: &Value, expected: &Value, file: &str) {
    // The text has everything: the order of the members, how a number is written, null.
    if json::to_string(found) != json::to_string(expected) {
        panic!("{file}\nchanged: {:?}", differences(found, expected));
    }
}

pub fn assert_unchanged(text: &str) {
    assert_unchanged_as(text, text);
}

/// The file goes in and comes out as `expected`, with the store in between and without it.
pub fn assert_unchanged_as(text: &str, expected: &str) {
    let expected = parse(expected);
    let doc = collection(text).into_doc();
    assert_same(&doc, &expected, text);
    assert_same(
        &exported(ExportKind::Collection, doc.clone(), EVERYTHING),
        &expected,
        text,
    );
    let back = through_the_store(vec![doc]).remove(0);
    assert_same(
        &exported(ExportKind::Collection, back, EVERYTHING),
        &expected,
        text,
    );
}

/// Everything that is true for every file that is accepted. Returns the document of a
/// collection.
pub fn check_file(path: &Path, original: &Value, import: Import) -> Option<Value> {
    let name = path.display().to_string();
    match import.content {
        Content::Collection(file) => {
            let version = file.version();
            let _ = file.preview(&Default::default());
            let doc = file.into_doc();
            // What the conversion changed: only lists of attributes, and the version.
            let changed = differences(original, &doc);
            let is_allowed = |path: &String| {
                let mut parts = path.rsplit('.');
                path == "info.schema" || (parts.next().is_some() && parts.next() == Some("auth"))
            };
            assert!(changed.iter().all(is_allowed), "{name}: {changed:?}");
            assert_eq!(
                changed.is_empty(),
                version == CollectionVersion::V2_1,
                "{name}"
            );

            let export = Export::new(ExportKind::Collection, doc.clone(), &[]);
            let check = export.check().clone();
            let text = export.into_text(EVERYTHING);
            assert_out(&doc, &parse(&text), BTreeSet::new(), &name);
            let cleared = exported(ExportKind::Collection, doc.clone(), Choices::default());
            assert_out(&doc, &cleared, listed(&check), &name);
            // Nothing is left that would be listed.
            let again = Export::new(ExportKind::Collection, cleared, &[]);
            assert_eq!(again.check().secrets.total, 0, "{name}");
            Some(doc)
        }
        Content::Variables(file) => {
            let kind = ExportKind::from(file.scope());
            let doc = file.into_value();
            // An answer of the API has a member around the file.
            let original = original.get("environment").unwrap_or(original);
            assert_same(&doc, original, &name);
            assert_same(&exported(kind, doc.clone(), EVERYTHING), original, &name);
            let check = Export::new(kind, doc.clone(), &[]).check().clone();
            let cleared = exported(kind, doc.clone(), Choices::default());
            assert_out(&doc, &cleared, listed(&check), &name);
            None
        }
        Content::Curl(_) => None,
    }
}

/// The places that the dialog lists, as paths of the document.
fn listed(check: &Check) -> BTreeSet<String> {
    assert_eq!(check.secrets.more() + check.secret_variables.more(), 0);
    let secrets = check.secrets.first.iter().map(|secret| secret.place.path());
    // The old form of `header` is one text, so the line is not a part of the path.
    let secrets = secrets.map(|path| path.split(" (line").next().unwrap_or_default().to_owned());
    // The login in an address has two members, and only one of them may be there.
    let secrets = secrets.flat_map(|path| match path.strip_suffix(".auth") {
        Some(url) if url.ends_with("url") => {
            vec![format!("{path}.user"), format!("{path}.password")]
        }
        _ => vec![path],
    });
    let variables = check.secret_variables.first.iter();
    let variables = variables.map(|variable| format!("{}.value", variable.place.path()));
    secrets.chain(variables).collect()
}

/// The file differs from the document in exactly these places, and in the domain of the schema.
fn assert_out(doc: &Value, out: &Value, places: BTreeSet<String>, name: &str) {
    let mut changed: BTreeSet<String> = differences(doc, out).into_iter().collect();
    if changed.remove("info.schema") {
        let schema = |doc: &Value| Some(doc.get("info")?.get("schema")?.as_str()?.to_owned());
        let expected = schema(doc)
            .unwrap()
            .replace("schema.postman.com", "schema.getpostman.com");
        assert_eq!(schema(out).unwrap(), expected, "{name}");
    }
    assert_eq!(changed, places, "{name}");
}

#[test]
fn official_files_come_out_as_they_went_in() {
    let mut docs = Vec::new();
    for path in official_files() {
        let original = parse(&std::fs::read_to_string(&path).unwrap());
        // Some files are there to be refused.
        if let Ok(import) = read_file(&path) {
            docs.extend(check_file(&path, &original, import).map(|doc| (path, doc)));
        }
    }
    assert!(docs.len() > 40, "only {} collections", docs.len());
    let back = through_the_store(docs.iter().map(|(_, doc)| doc.clone()).collect());
    for ((path, doc), back) in docs.iter().zip(back) {
        assert_out(doc, &back, BTreeSet::new(), &path.display().to_string());
    }
}

/// The value at a path such as `item[0].auth.basic[1].value`.
fn at<'a>(doc: &'a Value, path: &str) -> &'a Value {
    let mut value = doc;
    for part in path.split('.') {
        let (name, rows) = part.split_once('[').unwrap_or((part, ""));
        value = value
            .get(name)
            .unwrap_or_else(|| panic!("no {name} in {path}"));
        for row in rows.split(['[', ']']).filter(|row| !row.is_empty()) {
            value = &value.as_array().unwrap()[row.parse::<usize>().unwrap()];
        }
    }
    value
}

/// The check lists everything that the store encrypts. The two tables are apart, so this makes
/// sure that they do not drift.
#[test]
fn everything_that_the_store_encrypts_is_listed() {
    const TYPES: [&str; 14] = [
        "noauth", "apikey", "asap", "awsv4", "basic", "bearer", "digest", "edgegrid", "hawk",
        "jwt", "ntlm", "oauth1", "oauth2", "other",
    ];
    const KEYS: [&str; 33] = [
        "accessKey",
        "accessToken",
        "accessTokenUrl",
        "authId",
        "authKey",
        "authRequestParams",
        "challengeAlgorithm",
        "client_authentication",
        "clientId",
        "clientSecret",
        "clientToken",
        "code_verifier",
        "consumerKey",
        "consumerSecret",
        "key",
        "password",
        "payload",
        "privateKey",
        "privateKeyPassphrase",
        "redirect_uri",
        "refreshRequestParams",
        "refreshToken",
        "scope",
        "secret",
        "secretKey",
        "service",
        "sessionToken",
        "state",
        "token",
        "tokenRequestParams",
        "tokenSecret",
        "username",
        "value",
    ];
    let auth = |place: &str| {
        let attribute = |kind: &str, key: &str| match key {
            "authRequestParams" | "tokenRequestParams" | "refreshRequestParams" => format!(
                r#"{{"key":"{key}","value":[{{"key":"a","value":"{place} {kind} {key}"}},{{"key":"b","value":"{{{{b}}}}"}}]}}"#
            ),
            _ => format!(r#"{{"key":"{key}","value":"{place} {kind} {key}","type":"string"}}"#),
        };
        let types: Vec<String> = TYPES
            .iter()
            .map(|kind| {
                let rows: Vec<String> = KEYS.iter().map(|key| attribute(kind, key)).collect();
                format!(r#""{kind}":[{}]"#, rows.join(","))
            })
            .collect();
        format!(r#"{{"type":"basic",{}}}"#, types.join(","))
    };
    let doc = collection(&crate::v2_1(
        &format!(r#""auth":{},"variable":[{{"key":"a","type":"secret","value":"V"}},{{"key":"b","type":"secret","value":"{{{{a}}}}"}},{{"key":"c","value":"v"}}],"#, auth("root")),
        &format!(
            r#"[{{"auth":{},"item":[{{"request":{{"auth":{},"url":"u"}},"response":[{{"originalRequest":{{"auth":{}}}}}]}}]}}]"#,
            auth("folder"), auth("request"), auth("example")
        ),
    ))
    .into_doc();

    let sealed = std::cell::RefCell::new(BTreeSet::new());
    let vault = Vault::new("key-1", &SecretKey::random().unwrap());
    api_store::collection::split(doc.clone(), &|value| {
        sealed.borrow_mut().insert(json::to_string(value));
        vault.seal(value)
    })
    .unwrap();
    let export = Export::new(ExportKind::Collection, doc.clone(), &[]);
    let listed: BTreeSet<String> = listed(export.check())
        .iter()
        .map(|path| json::to_string(at(&doc, path)))
        .collect();
    let sealed = sealed.into_inner();
    let missing: Vec<&String> = sealed.difference(&listed).collect();
    assert!(missing.is_empty(), "{missing:?}");
    assert!(sealed.len() > 80, "{}", sealed.len());

    // What is only listed: a name as the value of a secret variable, and every attribute of a type
    // that is not known.
    let mut more: BTreeSet<&str> = BTreeSet::new();
    for text in listed.difference(&sealed) {
        match text.trim_matches('"').split_once(' ') {
            Some((_, rest)) if rest.starts_with("other ") => {}
            Some((_, rest)) => _ = more.insert(rest),
            None => assert_eq!(text, "\"{{a}}\""),
        }
    }
    assert_eq!(more, BTreeSet::new());
}

/// The values that only exist here stay here: they are in columns that an export does not read.
#[test]
fn local_values_never_leave_the_store() {
    let folder = tempfile::tempdir().unwrap();
    let mut conn = db::open(folder.path()).unwrap();
    let vault = Vault::new("key-1", &SecretKey::random().unwrap());
    let doc = collection(&crate::v2_1(
        r#""variable":[{"key":"a","value":"shared"},{"key":"b","value":""},{"key":"c","value":"sealed","type":"secret"}],"#,
        "[]",
    ))
    .into_doc();
    let tx = conn.transaction().unwrap();
    let workspace = api_store::collection::create_workspace(&tx, "Test").unwrap();
    let rows = api_store::collection::split(doc.clone(), &|value| vault.seal(value)).unwrap();
    api_store::collection::insert(&tx, &workspace, &rows, Trust::Untrusted).unwrap();
    let changed = tx
        .execute(
            "UPDATE variable SET local_state = 'value', local_value = '\"LOCAL\"' WHERE key <> 'c'",
            [],
        )
        .unwrap();
    assert_eq!(changed, 2);
    tx.commit().unwrap();

    let open = |id: &str| Ok(vault.open(&SealedSecret::load(&conn, id)?)?);
    let back = api_store::collection::export(&conn, &rows.id, &open).unwrap();
    let export = Export::new(ExportKind::Collection, back, &[true, true, false]);
    let check = export.check();
    assert_eq!((check.only_local, check.local_and_shared), (1, 1));
    let text = export.into_text(EVERYTHING);
    assert!(!text.contains("LOCAL"));
    assert_same(&parse(&text), &doc, "local values");
}
