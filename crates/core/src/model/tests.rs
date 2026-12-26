#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::borrow::Cow;

use proptest::prelude::*;

use super::*;
use crate::json::{Value, parse, to_string};

/// Made by `fixtures/make.mjs` with postman-collection 5.3.1.
const SDK: &str = include_str!("fixtures/sdk.json");

fn sdk() -> Value {
    parse(SDK).unwrap()
}

fn item(text: &str) -> Item {
    Item::parse(text).unwrap()
}

fn url_of(item: &Item) -> &Value {
    item.members().get("request").unwrap().get("url").unwrap()
}

#[test]
fn new_documents_equal_what_the_sdk_writes() {
    let sdk = sdk();
    assert_eq!(
        sdk.get("sdk").unwrap().as_str(),
        Some("postman-collection 5.3.1")
    );
    let collection = Collection::new("collection-id", "New Collection");
    let folder = Item::new_folder("folder-id", "New Folder");
    let request = Item::new_request("request-id", "New Request");
    assert!(collection.clone().into_value() == *sdk.get("collection").unwrap());
    assert!(folder.clone().into_value() == *sdk.get("folder").unwrap());
    assert!(request.clone().into_value() == *sdk.get("request").unwrap());

    // The same three put together as one file.
    let mut second = request.clone();
    second.set_id("request-2-id");
    let mut folder = folder.into_value();
    folder
        .get_mut("item")
        .unwrap()
        .as_array_mut()
        .unwrap()
        .push(request.into_value());
    let mut whole = collection.into_value();
    let items = whole.get_mut("item").unwrap().as_array_mut().unwrap();
    items.push(folder);
    items.push(second.into_value());
    assert!(
        whole == *sdk.get("nested").unwrap(),
        "{}",
        to_string(&whole)
    );
}

#[test]
fn new_documents_read_back() {
    let collection = Collection::new("c", "Shop");
    assert_eq!(collection.id().as_deref(), Some("c"));
    assert_eq!(collection.name().as_deref(), Some("Shop"));
    assert_eq!(collection.schema().as_deref(), Some(SCHEMA_V2_1));
    assert_eq!(collection.description(), None);
    assert_eq!(collection.items().count(), 0);

    let folder = Item::new_folder("f", "Orders");
    assert_eq!(folder.kind(), ItemKind::Folder);
    assert_eq!((folder.method(), folder.url_text()), (None, None));

    let request = Item::new_request("r", "List");
    assert_eq!(request.kind(), ItemKind::Request);
    assert_eq!(request.id().as_deref(), Some("r"));
    assert_eq!(request.name().as_deref(), Some("List"));
    assert_eq!(request.method().as_deref(), Some("GET"));
    assert_eq!(request.url_text().as_deref(), Some(""));
    assert!(Item::parse(&request.to_json()).unwrap() == request);
}

/// The address members of a URL object, without `raw`. Order does not matter here: we write
/// the order of a Postman export, the SDK has its own.
fn address_members(url: &Value) -> Vec<(String, String)> {
    let mut members: Vec<(String, String)> = url
        .as_object()
        .unwrap()
        .iter()
        .filter(|(key, _)| *key != *"raw")
        .map(|(key, value)| (key.to_string_lossy().into_owned(), to_string(value)))
        .collect();
    members.sort();
    members
}

#[test]
fn a_typed_address_gives_the_parts_of_the_sdk() {
    let sdk = sdk();
    let cases = sdk.get("urls").unwrap().as_array().unwrap();
    assert!(cases.len() > 25);
    for case in cases {
        let text = case.get("text").unwrap().as_str().unwrap();
        let mut request = Item::new_request("r", "n");
        request.set_url(text).unwrap();
        let url = url_of(&request);
        assert_eq!(
            address_members(url),
            address_members(case.get("json").unwrap()),
            "{text:?}"
        );
        assert_eq!(request.url_text().as_deref(), Some(text), "{text:?}");
        // `raw` is written together with the parts. Nothing is written for no change.
        let raw = url.get("raw").and_then(Value::as_str);
        assert_eq!(raw, (!text.is_empty()).then_some(text), "{text:?}");
        // The parts are the ones of the typed text.
        let mut typed = crate::url::UrlParts::parse(text);
        typed.written_head = None;
        assert_eq!(
            request.url().unwrap().to_string(),
            typed.to_string(),
            "{text:?}"
        );
    }
}

#[test]
fn a_url_object_reads_like_in_the_sdk() {
    let sdk = sdk();
    let cases = sdk.get("objects").unwrap().as_array().unwrap();
    assert!(cases.len() > 15);
    for case in cases {
        let object = case.get("object").unwrap();
        let expected = case.get("text").unwrap().as_str().unwrap();
        let request = item(&format!(r#"{{"request":{{"url":{}}}}}"#, to_string(object)));
        let only_raw = object.as_object().unwrap().len() == 1 && object.get("raw").is_some();
        if only_raw {
            // The SDK reads nothing from such an object. We read `raw`, as the engine does
            // before sending (data model section 4).
            assert_eq!(expected, "");
            assert_eq!(
                request.url_text(),
                object.get("raw").unwrap().as_str().map(str::to_owned)
            );
        } else {
            assert_eq!(
                request.url_text().as_deref(),
                Some(expected),
                "{}",
                to_string(object)
            );
        }
    }
}

#[test]
fn every_form_of_request_and_url_is_read() {
    for (text, method, url) in [
        (
            r#"{"request":"https://a.b/c"}"#,
            Some("GET"),
            Some("https://a.b/c"),
        ),
        (r#"{"request":{"url":"a.b"}}"#, Some("GET"), Some("a.b")),
        (
            r#"{"request":{"method":"purge","url":{"raw":"x"}}}"#,
            Some("purge"),
            Some("x"),
        ),
        (r#"{"request":{"method":7,"url":null}}"#, Some("GET"), None),
        (r#"{"request":{}}"#, Some("GET"), None),
        (r#"{"request":null}"#, None, None),
        (r#"{}"#, None, None),
        (
            r#"{"request":{"url":{"host":["a",{"type":"x","value":"b"}],"path":[{"value":"p"},1]}}}"#,
            Some("GET"),
            Some("a.b/p/1"),
        ),
    ] {
        let item = item(text);
        assert_eq!(item.kind(), ItemKind::Request);
        assert_eq!(item.method().as_deref(), method, "{text}");
        assert_eq!(item.url_text().as_deref(), url, "{text}");
    }
    assert_eq!(item(r#"{"item":null}"#).kind(), ItemKind::Folder);
    assert_eq!(Item::parse("[]"), Err(ModelError::NotAnObject));
    assert!(matches!(Item::parse("{"), Err(ModelError::Json(_))));
    assert_eq!(Collection::parse("3"), Err(ModelError::NotAnObject));
}

#[test]
fn what_is_not_touched_is_not_written_again() {
    // Unknown fields, odd forms, duplicate keys and long numbers at every level.
    let text = r#"{"x":1E5,"name":"a","name":"b","request":{"method":"GET","auth":null,"url":{"raw":"u","z":{},"raw":"https://a.b/c?x=1"},"2":0,"description":{"content":"d","type":"text/markdown","more":[1.0]}},"response":[{"q":"\ud800","code":2e2}],"n":1234567890123456789012345}"#;
    let mut item = item(text);
    assert_eq!(item.to_json(), text);
    // Setting what is already there changes nothing, not even the form.
    item.set_name("b");
    item.set_method("GET").unwrap();
    item.set_url("https://a.b/c?x=1").unwrap();
    item.set_description(Some("d"));
    assert_eq!(item.to_json(), text);

    item.set_name("c");
    assert_eq!(
        item.to_json(),
        text.replace(r#""name":"b""#, r#""name":"c""#)
    );
    item.set_description(Some("new"));
    assert!(
        item.to_json()
            .contains(r#""description":{"content":"new","type":"text/markdown","more":[1.0]}"#)
    );
    item.set_method("POST").unwrap();
    assert!(
        item.to_json()
            .contains(r#""request":{"method":"POST","auth":null,"url""#)
    );
}

#[test]
fn a_text_stays_a_text() {
    let mut request = item(r#"{"name":"n","request":"https://a.b/c"}"#);
    request.set_url("https://a.b/d").unwrap();
    request.set_method("GET").unwrap();
    assert_eq!(
        request.to_json(),
        r#"{"name":"n","request":"https://a.b/d"}"#
    );
    // Another method cannot be said in a text.
    request.set_method("POST").unwrap();
    assert_eq!(
        request.to_json(),
        r#"{"name":"n","request":{"url":"https://a.b/d","method":"POST"}}"#
    );
    request.set_url("x.y").unwrap();
    assert_eq!(
        request.to_json(),
        r#"{"name":"n","request":{"url":"x.y","method":"POST"}}"#
    );

    let mut bare = item(r#"{"name":"n"}"#);
    bare.set_url("a.b/c").unwrap();
    assert_eq!(
        bare.to_json(),
        r#"{"name":"n","request":{"url":{"raw":"a.b/c","host":["a","b"],"path":["c"]}}}"#
    );
    assert_eq!(bare.method().as_deref(), Some("GET"));
}

#[test]
fn a_new_address_leaves_no_part_of_the_old_one() {
    let mut request = item(
        r#"{"request":{"url":{"raw":"https://u:p@old.example:8443/v1/items?x=1#top","protocol":"https","auth":{"user":"u","password":"p"},"host":["old","example"],"port":"8443","path":["v1","items"],"query":[{"key":"x","value":"1"}],"hash":"top","own":{"kept":true}}}}"#,
    );
    request.set_url("new.example").unwrap();
    assert_eq!(
        request.to_json(),
        r#"{"request":{"url":{"raw":"new.example","host":["new","example"],"own":{"kept":true}}}}"#
    );
    // New parts are placed in the order of a Postman export, around what is there.
    request.set_url("http://new.example:81/a?k=v#h").unwrap();
    assert_eq!(
        request.to_json(),
        r#"{"request":{"url":{"raw":"http://new.example:81/a?k=v#h","protocol":"http","host":["new","example"],"port":"81","path":["a"],"query":[{"key":"k","value":"v"}],"hash":"h","own":{"kept":true}}}}"#
    );
    // An object that only had `raw` gets its parts as soon as the address changes.
    let mut imported = item(r#"{"request":{"url":{"raw":"a.b/x"}}}"#);
    imported.set_url("a.b/x").unwrap();
    assert_eq!(imported.to_json(), r#"{"request":{"url":{"raw":"a.b/x"}}}"#);
    imported.set_url("a.b/y").unwrap();
    assert_eq!(
        imported.to_json(),
        r#"{"request":{"url":{"raw":"a.b/y","host":["a","b"],"path":["y"]}}}"#
    );
    // Parts win over a `raw` that says something else, as in Postman.
    let stale = item(r#"{"request":{"url":{"raw":"https://old/x","host":["new"],"path":["y"]}}}"#);
    assert_eq!(stale.url_text().as_deref(), Some("new/y"));
}

#[test]
fn query_rows_keep_their_fields_and_disabled_rows_their_place() {
    let mut request = item(
        r#"{"request":{"url":{"raw":"a.b?a=1&b=2&a=3","host":["a","b"],"query":[
            {"key":"a","value":"1","description":"first a","x":1},
            {"key":"off","value":"0","disabled":true,"description":"not sent"},
            {"key":"b","value":"2","description":{"content":"b","type":"text/plain"}},
            {"key":"a","value":"3","description":"second a"}]}}}"#,
    );
    assert_eq!(request.url_text().as_deref(), Some("a.b?a=1&b=2&a=3"));
    request.set_url("a.b?a=9&a=3&c").unwrap();
    assert_eq!(
        to_string(url_of(&request).get("query").unwrap()),
        concat!(
            r#"[{"key":"a","value":"9","description":"first a","x":1},"#,
            r#"{"key":"off","value":"0","disabled":true,"description":"not sent"},"#,
            r#"{"key":"a","value":"3","description":"second a"},"#,
            r#"{"key":"c","value":null}]"#
        )
    );
    // Without a query in the address only the disabled row is left. It is not in the text.
    request.set_url("a.b").unwrap();
    assert_eq!(
        to_string(url_of(&request).get("query").unwrap()),
        r#"[{"key":"off","value":"0","disabled":true,"description":"not sent"}]"#
    );
    assert_eq!(request.url_text().as_deref(), Some("a.b"));
}

#[test]
fn a_renamed_path_variable_keeps_its_value() {
    let mut request = item(
        r#"{"request":{"url":{"raw":"a.b/users/:id/posts/:post","host":["a","b"],"path":["users",":id","posts",":post"],"variable":[
            {"key":"id","value":"7","description":"the user"},{"key":"post","value":9,"type":"number"}]}}}"#,
    );
    request
        .set_url("a.b/users/:userId/posts/:post/:extra")
        .unwrap();
    assert_eq!(
        to_string(url_of(&request).get("variable").unwrap()),
        concat!(
            r#"[{"key":"userId","value":"7","description":"the user"},"#,
            r#"{"key":"post","value":9,"type":"number"},"#,
            r#"{"type":"any","key":"extra"}]"#
        )
    );
    request.set_url("a.b/users").unwrap();
    assert!(url_of(&request).get("variable").is_none());
}

#[test]
fn descriptions_keep_their_form() {
    for (before, after) in [
        (
            r#"{"description":"old","item":[]}"#,
            r#"{"description":"new","item":[]}"#,
        ),
        (
            r#"{"description":{"content":"old","type":"text/markdown"},"item":[]}"#,
            r#"{"description":{"content":"new","type":"text/markdown"},"item":[]}"#,
        ),
        (
            r#"{"description":null,"item":[]}"#,
            r#"{"description":"new","item":[]}"#,
        ),
        (r#"{"item":[]}"#, r#"{"item":[],"description":"new"}"#),
        // A request has its description inside `request`, unless the file has it outside.
        (
            r#"{"request":{"url":"u"}}"#,
            r#"{"request":{"url":"u","description":"new"}}"#,
        ),
        (
            r#"{"request":"u"}"#,
            r#"{"request":{"url":"u","method":"GET","description":"new"}}"#,
        ),
        (
            r#"{"description":"old","request":{"url":"u"}}"#,
            r#"{"description":"new","request":{"url":"u"}}"#,
        ),
        (
            r#"{"description":"outer","request":{"description":"old"}}"#,
            r#"{"description":"outer","request":{"description":"new"}}"#,
        ),
    ] {
        let mut item = item(before);
        item.set_description(Some("new"));
        assert_eq!(item.to_json(), after);
        assert_eq!(item.description().as_deref(), Some("new"));
    }
    // `null` and "not there" both read as no description, and neither is rewritten.
    for text in [r#"{"description":null,"item":[]}"#, r#"{"request":"u"}"#] {
        let mut item = item(text);
        assert_eq!(item.description(), None);
        item.set_description(None);
        assert_eq!(item.to_json(), text);
    }
    let mut folder = item(r#"{"description":{"content":"x"},"item":[]}"#);
    folder.set_description(None);
    assert_eq!(folder.to_json(), r#"{"item":[]}"#);
    // A request with a description at both places: after "removed", none of them shows.
    // Otherwise the Docs tab would fill itself again with a text nobody typed.
    let mut both = item(r#"{"description":"","request":{"description":"inner","url":"u"}}"#);
    assert_eq!(both.description().as_deref(), Some("inner"));
    both.set_description(None);
    assert_eq!(both.description(), None);
    assert_eq!(both.to_json(), r#"{"request":{"url":"u"}}"#);
}

#[test]
fn a_folder_has_no_request() {
    let mut folder = Item::new_folder("f", "F");
    assert_eq!(folder.set_url("a.b"), Err(ModelError::NotARequest));
    assert_eq!(folder.set_method("POST"), Err(ModelError::NotARequest));
    assert!(folder == Item::new_folder("f", "F"));
    let nested = item(r#"{"item":[{"name":"a","item":[]},3,{"name":"b","request":"u"},null]}"#);
    let names: Vec<_> = nested
        .view()
        .children()
        .map(|child| child.name().unwrap().into_owned())
        .collect();
    assert_eq!(names, ["a", "b"]);
}

#[test]
fn collection_info_is_read_and_written() {
    let text = r#"{"info":{"_postman_id":"i","name":"Old","description":{"content":"about","type":"text/plain"},"schema":"s","own":1},"item":[{"name":"x"}],"z":null}"#;
    let mut collection = Collection::parse(text).unwrap();
    assert_eq!(collection.name().as_deref(), Some("Old"));
    assert_eq!(collection.description().as_deref(), Some("about"));
    assert_eq!(collection.items().count(), 1);
    collection.set_name("Old");
    collection.set_id("i");
    assert_eq!(collection.to_json(), text);
    collection.set_name("New");
    collection.set_description(Some("changed"));
    collection.set_id("j");
    assert_eq!(
        collection.to_json(),
        r#"{"info":{"_postman_id":"j","name":"New","description":{"content":"changed","type":"text/plain"},"schema":"s","own":1},"item":[{"name":"x"}],"z":null}"#
    );
    // A root without usable `info` gets one.
    for text in [r#"{"item":[]}"#, r#"{"item":[],"info":null}"#] {
        let mut bare = Collection::parse(text).unwrap();
        assert_eq!(bare.name(), None);
        bare.set_name("N");
        assert_eq!(bare.to_json(), r#"{"item":[],"info":{"name":"N"}}"#);
    }
}

#[test]
fn added_names_and_ids_go_to_the_front() {
    let mut request = item(r#"{"request":"u","response":[]}"#);
    request.set_name("n");
    request.set_id("i");
    assert_eq!(
        request.to_json(),
        r#"{"id":"i","name":"n","request":"u","response":[]}"#
    );
}

#[test]
fn debug_output_shows_no_content() {
    let request = item(r#"{"name":"s3cret","request":{"url":"https://s3cret@a.b"}}"#);
    let collection = Collection::new("s3cret", "s3cret");
    let text = format!(
        "{request:?} {:?} {collection:?} {:?}",
        request.view(),
        request.url()
    );
    assert!(!text.contains("s3cret"), "{text}");
    assert!(
        text.starts_with("Item(Object(2 members)) ItemRef("),
        "{text}"
    );
}

fn url_text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        4 => "[a-z0-9]{0,4}",
        1 => "\\{\\{[a-z.&=/:#? ]{0,5}\\}\\}",
        1 => ":[a-z]{1,3}",
        1 => Just("{{".to_owned()),
        1 => Just("}}".to_owned()),
        1 => "[é %😀]",
    ];
    let separator = prop::sample::select(vec![
        "", "", ".", "/", "/", "?", "&", "=", "#", ":", "@", "://", "https://", "\\", " ",
    ]);
    prop::collection::vec((piece, separator), 0..12).prop_map(|parts| {
        parts
            .into_iter()
            .map(|(piece, separator)| format!("{piece}{separator}"))
            .collect()
    })
}

proptest! {
    // Failures are not written to a file next to the sources: a fixed case becomes a test.
    #![proptest_config(ProptestConfig {
        cases: std::env::var("CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(2_000),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Whatever was there before, the object says the new address and nothing else.
    #[test]
    fn the_last_address_is_the_one_that_counts(first in url_text(), second in url_text()) {
        let mut request = Item::new_request("r", "n");
        request.set_url(&first).unwrap();
        prop_assert_eq!(request.url_text(), Some(first.clone()));
        request.set_url(&second).unwrap();
        prop_assert_eq!(request.url_text(), Some(second.clone()));

        let mut fresh = Item::new_request("r", "n");
        fresh.set_url(&second).unwrap();
        // Rows of query and path variables may differ in what they kept, not in what they say.
        let said = |item: &Item| {
            let parts = item.url().unwrap();
            (parts.to_string(), parts.path_variables().into_iter().map(str::to_owned).collect::<Vec<_>>())
        };
        prop_assert_eq!(said(&request), said(&fresh));
        let plain = |item: &Item| {
            let url = url_of(item).as_object().unwrap();
            let mut members = ["raw", "protocol", "auth", "host", "port", "path", "hash"]
                .map(|key| url.get(key).map(to_string));
            // A new request that never had an address has no `raw`; an emptied one has `""`.
            members[0].get_or_insert_with(|| "\"\"".to_owned());
            members
        };
        prop_assert_eq!(plain(&request), plain(&fresh));
        let keys = |item: &Item| {
            let rows = url_of(item).get("variable").and_then(Value::as_array);
            rows.into_iter()
                .flatten()
                .map(|row| to_string(row.get("key").unwrap()))
                .collect::<Vec<_>>()
        };
        prop_assert_eq!(keys(&request), keys(&fresh));

        // A text form holds the address as it is.
        let mut text_form = Item::parse(r#"{"request":"x"}"#).unwrap();
        text_form.set_url(&second).unwrap();
        prop_assert_eq!(text_form.url_text(), Some(second));
    }
}

/// Names that the model reads, and some that it does not know.
const NAMES: [&str; 28] = [
    "id",
    "name",
    "description",
    "request",
    "item",
    "url",
    "method",
    "raw",
    "protocol",
    "auth",
    "user",
    "password",
    "host",
    "port",
    "path",
    "query",
    "hash",
    "variable",
    "key",
    "value",
    "disabled",
    "content",
    "type",
    "info",
    "_postman_id",
    "schema",
    "x-unknown",
    "event",
];

/// The members of a URL object that say the address. An edit of the address may write them.
const ADDRESS: [&str; 9] = [
    "raw", "protocol", "auth", "host", "port", "path", "query", "hash", "variable",
];

fn members(inner: impl Strategy<Value = Value>) -> impl Strategy<Value = Value> {
    prop::collection::vec((prop::sample::select(NAMES.to_vec()), inner), 0..7).prop_map(|list| {
        let members = list.into_iter().map(|(key, value)| (key.into(), value));
        Value::Object(members.collect())
    })
}

/// A tree of any shape that uses the names of the format: every member that the model reads
/// is at times a text, a number, a list, an object or `null`, is missing, or is there twice.
fn hostile() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        1 => Just(Value::Null),
        1 => any::<bool>().prop_map(Value::Bool),
        1 => (-3i64..1000).prop_map(|n| Value::Number(n.into())),
        4 => url_text().prop_map(Value::string),
        1 => ".{0,6}".prop_map(Value::string),
        // A text that is not Unicode: half of a pair.
        1 => Just(parse(r#""\uD83D half""#).unwrap()),
    ];
    leaf.prop_recursive(5, 40, 6, |inner| {
        prop_oneof![
            1 => prop::collection::vec(inner.clone(), 0..5).prop_map(Value::Array),
            3 => members(inner),
        ]
    })
}

#[derive(Clone, Debug)]
enum Edit {
    Id(String),
    Name(String),
    Method(String),
    Url(String),
    Description(Option<String>),
}

fn edit() -> impl Strategy<Value = Edit> {
    let methods = vec!["GET", "POST", "get", "", "PROPFIND", "A B"];
    prop_oneof![
        1 => "[a-z]{0,3}".prop_map(Edit::Id),
        1 => ".{0,5}".prop_map(Edit::Name),
        1 => prop::sample::select(methods).prop_map(|method| Edit::Method(method.to_owned())),
        3 => url_text().prop_map(Edit::Url),
        2 => prop::option::of(".{0,5}").prop_map(Edit::Description),
    ]
}

/// The members that are not named: their order, their values, and those that are there twice.
fn rest(members: &Object, named: &[&str]) -> String {
    let rest: Object = members
        .iter()
        .filter(|(key, _)| !named.iter().any(|name| *key == **name))
        .cloned()
        .collect();
    to_string(&Value::Object(rest))
}

fn rest_of(value: Option<&Value>, named: &[&str]) -> Option<String> {
    value
        .and_then(Value::as_object)
        .map(|members| rest(members, named))
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(2_000),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// No document makes the model panic, an edit says afterwards what was set, and what the
    /// edit does not name is still there (data model section 4: unknown fields survive).
    #[test]
    fn any_item_can_be_edited_and_keeps_what_the_edit_does_not_name(
        doc in members(hostile()),
        edits in prop::collection::vec(edit(), 1..5),
    ) {
        let mut item = Item::from_value(doc).unwrap();
        for edit in edits {
            let before = item.clone();
            let _ = (item.kind(), item.id(), item.name(), item.description(), item.method());
            let _ = (item.url_text(), item.url(), item.view().children().count());
            let _ = format!("{item:?}");
            let is_request = item.kind() == ItemKind::Request;
            let old_request = before.members().get("request");
            let request = |item: &Item| item.members().get("request").cloned();
            match &edit {
                Edit::Id(id) => {
                    item.set_id(id);
                    prop_assert_eq!(item.id().map(Cow::into_owned), Some(id.clone()));
                    prop_assert_eq!(rest(item.members(), &["id"]), rest(before.members(), &["id"]));
                }
                Edit::Name(name) => {
                    item.set_name(name);
                    prop_assert_eq!(item.name().map(Cow::into_owned), Some(name.clone()));
                    prop_assert_eq!(
                        rest(item.members(), &["name"]),
                        rest(before.members(), &["name"])
                    );
                }
                Edit::Method(method) => {
                    prop_assert_eq!(item.set_method(method).is_ok(), is_request);
                    if !is_request {
                        prop_assert!(item == before);
                        continue;
                    }
                    prop_assert_eq!(item.method().map(Cow::into_owned), Some(method.clone()));
                    prop_assert_eq!(
                        rest(item.members(), &["request"]),
                        rest(before.members(), &["request"])
                    );
                    if let Some(Value::Object(old)) = old_request {
                        prop_assert_eq!(
                            rest_of(request(&item).as_ref(), &["method"]),
                            Some(rest(old, &["method"]))
                        );
                    }
                }
                Edit::Url(text) => {
                    prop_assert_eq!(item.set_url(text).is_ok(), is_request);
                    if !is_request {
                        prop_assert!(item == before);
                        continue;
                    }
                    prop_assert_eq!(item.url_text(), Some(text.clone()));
                    // The parts are those of the text. Only what parts cannot say is missing:
                    // spaces in front and the like, which `raw` keeps.
                    let parts = |mut parts: crate::url::UrlParts| {
                        parts.written_head = None;
                        parts
                    };
                    let typed = parts(crate::url::UrlParts::parse(text));
                    prop_assert!(item.url().map(parts) == Some(typed));
                    prop_assert_eq!(
                        rest(item.members(), &["request"]),
                        rest(before.members(), &["request"])
                    );
                    if let Some(Value::Object(old)) = old_request {
                        let new = request(&item);
                        prop_assert_eq!(rest_of(new.as_ref(), &["url"]), Some(rest(old, &["url"])));
                        if let Some(Value::Object(old_url)) = old.get("url") {
                            let new_url = new.as_ref().and_then(|request| request.get("url"));
                            prop_assert_eq!(
                                rest_of(new_url, &ADDRESS),
                                Some(rest(old_url, &ADDRESS))
                            );
                        }
                    }
                    // The same address once more changes nothing at all.
                    let written = item.clone();
                    item.set_url(text).unwrap();
                    prop_assert!(item == written);
                }
                Edit::Description(description) => {
                    item.set_description(description.as_deref());
                    prop_assert_eq!(item.description(), description.clone());
                    let named = ["description", "request"];
                    prop_assert_eq!(rest(item.members(), &named), rest(before.members(), &named));
                    if let Some(Value::Object(old)) = old_request {
                        prop_assert_eq!(
                            rest_of(request(&item).as_ref(), &["description"]),
                            Some(rest(old, &["description"]))
                        );
                    }
                }
            }
            // What is written reads back as the same document.
            prop_assert!(Item::parse(&item.to_json()).unwrap() == item);
        }
    }

    #[test]
    fn any_collection_can_be_edited_and_keeps_what_the_edit_does_not_name(
        doc in members(hostile()),
        edits in prop::collection::vec(edit(), 1..5),
    ) {
        let mut collection = Collection::from_value(doc).unwrap();
        for edit in edits {
            let before = collection.clone();
            let _ = (collection.id(), collection.name(), collection.schema());
            let _ = (collection.description(), collection.items().count());
            let _ = format!("{collection:?}");
            let named = match &edit {
                Edit::Id(id) => {
                    collection.set_id(id);
                    prop_assert_eq!(collection.id().map(Cow::into_owned), Some(id.clone()));
                    "_postman_id"
                }
                Edit::Name(name) => {
                    collection.set_name(name);
                    prop_assert_eq!(collection.name().map(Cow::into_owned), Some(name.clone()));
                    "name"
                }
                Edit::Description(description) => {
                    collection.set_description(description.as_deref());
                    prop_assert_eq!(collection.description(), description.clone());
                    "description"
                }
                Edit::Method(_) | Edit::Url(_) => continue,
            };
            prop_assert_eq!(
                rest(collection.members(), &["info"]),
                rest(before.members(), &["info"])
            );
            if let Some(Value::Object(old)) = before.members().get("info") {
                prop_assert_eq!(
                    rest_of(collection.members().get("info"), &[named]),
                    Some(rest(old, &[named]))
                );
            }
            prop_assert!(Collection::parse(&collection.to_json()).unwrap() == collection);
        }
    }
}
