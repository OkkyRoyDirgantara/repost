//! From a cURL command to a request.

use api_core::json::{self, Value};
use api_core::model::Item;
use api_formats::curl_request::{CurlImport, FilePart, FileToPick};
use api_formats::import::Content;

use crate::{parse, read};

fn curl(command: &str) -> CurlImport {
    match read(command).unwrap().content {
        Content::Curl(request) => request,
        other => panic!("{other:?}"),
    }
}

fn fixture(text: &str) -> Vec<Value> {
    parse(text).as_array().unwrap().to_vec()
}

fn text<'a>(owner: &'a Value, key: &str) -> Option<&'a str> {
    owner.get(key).and_then(Value::as_str)
}

fn rows(table: Option<&Value>) -> Vec<(String, String)> {
    let rows = table.and_then(Value::as_array).into_iter().flatten();
    rows.map(|row| {
        (
            text(row, "key").unwrap().to_owned(),
            text(row, "value").unwrap().to_owned(),
        )
    })
    .collect()
}

/// `requests.json` comes from the SDK of Postman, see `tools/fixtures/transfer`.
#[test]
fn requests_have_the_form_of_the_sdk() {
    let cases = fixture(include_str!("../fixtures/transfer/requests.json"));
    assert_eq!(cases.len(), 14);
    for case in cases {
        let command = text(&case, "command").unwrap();
        let item = curl(command).into_item("id").into_value();
        assert_eq!(
            json::to_string(&item),
            json::to_string(case.get("item").unwrap()),
            "{command}"
        );
    }
}

/// The commands of "Copy as cURL", written by the functions of the browsers themselves, next to
/// the request that each one got. Chrome and Firefox also have a form for Windows.
#[test]
fn commands_of_browsers_become_the_same_request() {
    let safari = fixture(include_str!("../fixtures/transfer/safari.json"));
    let others = fixture(include_str!("../fixtures/curl/browsers.json"));
    assert_eq!((safari.len(), others.len()), (97, 236));
    for case in safari.iter().chain(&others) {
        assert_same_request(case);
    }
}

fn assert_same_request(case: &Value) {
    let command = text(case, "command").unwrap();
    let import = curl(command);
    // Safari and Firefox write \xe9 for é, which a real shell would send as one broken byte.
    let known = ["bytes that are not UTF-8 (read as Latin-1)"];
    assert!(
        import.unused().is_empty() || import.unused() == known,
        "{command}"
    );
    let item = import.into_item("id").into_value();
    let request = item.get("request").unwrap();
    assert_eq!(text(request, "method"), text(case, "method"), "{command}");
    let url = request.get("url").unwrap();
    assert_eq!(text(url, "raw"), text(case, "url"), "{command}");
    let insecure = case.get("insecure").and_then(Value::as_bool) == Some(true);
    let behavior = item.get("protocolProfileBehavior").map(json::to_string);
    let expected = insecure.then(|| r#"{"strictSSL":false}"#.to_owned());
    assert_eq!(behavior, expected, "{command}");

    let mut headers = Vec::new();
    for pair in case.get("headers").unwrap().as_array().unwrap() {
        let part = |at: usize| pair.as_array().unwrap()[at].as_str().unwrap().trim();
        headers.push((part(0).to_lowercase(), part(1).to_owned()));
    }
    let body = request.get("body");
    match (body.and_then(|body| text(body, "mode")), text(case, "body")) {
        (None, None) => {}
        (Some("raw"), Some(sent)) => {
            assert_eq!(text(body.unwrap(), "raw"), Some(sent), "{command}");
        }
        (Some("urlencoded"), Some(_)) => {
            let expected = [
                ("user", "a@b.c"),
                ("pass", "p&w! x"),
                ("remember", ""),
                ("t[]", "1"),
            ];
            let expected = expected.map(|(key, value)| (key.to_owned(), value.to_owned()));
            assert_eq!(rows(body.unwrap().get("urlencoded")), expected);
        }
        (Some("formdata"), Some(sent)) => {
            // The boundary is made new for every request.
            headers.retain(|(name, _)| name != "content-type");
            let title = r#"{"key":"title","value":"It's \"x\" & y","type":"text"}"#;
            let photo =
                r#"{"key":"photo","type":"file","src":"a b.png","contentType":"image/png"}"#;
            let expected = if sent.contains("photo") {
                format!("[{title},{photo}]")
            } else {
                format!("[{title}]")
            };
            let found = json::to_string(body.unwrap().get("formdata").unwrap());
            assert_eq!(found, expected, "{command}");
        }
        other => panic!("{command}: {other:?}"),
    }
    let found = rows(request.get("header")).into_iter();
    let mut found: Vec<_> = found
        .map(|(name, value)| (name.to_lowercase(), value.trim().to_owned()))
        .collect();
    found.sort();
    headers.sort();
    assert_eq!(found, headers, "{command}");
}

#[test]
fn what_is_not_used_and_what_has_to_be_picked_is_told() {
    let import = curl(
        "curl https://a.test/up -x http://proxy.test:8080 --cert me.pem -m 5 --retry 3 \
         -F note=hi -F 'photo=@~/a b.png' -F 'text=<notes.txt'",
    );
    let files: Vec<(FilePart, &str)> = import
        .files()
        .iter()
        .map(|file| (file.part, &*file.location))
        .collect();
    assert!(
        files.contains(&(FilePart::FormRow(1), "~/a b.png")),
        "{files:?}"
    );
    let unused = import.unused().join(" ");
    for option in ["proxy", "cert", "max-time", "retry"] {
        assert!(unused.contains(option), "{option} is not in {unused:?}");
    }
    let import = curl("curl https://a.test/up --data-binary @big.bin");
    let expected = FileToPick {
        part: FilePart::Body,
        location: "big.bin".into(),
    };
    assert_eq!(import.files(), [expected]);
    assert!(curl("curl https://a.test").unused().is_empty());
}

#[test]
fn the_name_is_the_address_without_anything_secret() {
    for (command, name) in [
        (
            "curl 'https://user:pw@a.test:81/x/y?token=1#z'",
            "https://a.test:81/x/y",
        ),
        ("curl a.test", "a.test"),
        ("curl {{baseUrl}}/users", "{{baseUrl}}/users"),
        (
            "curl 'https://a.test/a?x=https://b.test'",
            "https://a.test/a",
        ),
    ] {
        assert_eq!(curl(command).name(), name, "{command}");
    }
}

#[test]
fn a_command_replaces_the_request_of_an_open_tab() {
    let mut item = Item::from_value(parse(
        r#"{"id":"7","name":"Mine","request":{"method":"DELETE","header":[{"key":"Old","value":"1"}],"auth":{"type":"noauth"},"body":{"mode":"raw","raw":"old"},"url":{"raw":"https://old.test?a=1","host":["old","test"],"query":[{"key":"a","value":"1"},{"key":"off","value":"2","disabled":true}],"x":1},"description":"Why","y":2},"response":[{"name":"200"}],"event":[{"listen":"test"}],"protocolProfileBehavior":{"strictSSL":false,"followRedirects":false,"disableCookies":true}}"#,
    ))
    .unwrap();
    curl("curl -L https://new.test/x -u u:p -d '{\"a\":1}' -H 'Content-Type: application/json'")
        .write_to(&mut item);
    let expected = r#"{"id":"7","name":"Mine","request":{"method":"POST","header":[{"key":"Content-Type","value":"application/json"}],"auth":{"type":"basic","basic":[{"key":"username","value":"u","type":"string"},{"key":"password","value":"p","type":"string"}]},"body":{"mode":"raw","raw":"{\"a\":1}","options":{"raw":{"language":"json"}}},"url":{"raw":"https://new.test/x","protocol":"https","host":["new","test"],"path":["x"],"query":[],"variable":[]},"description":"Why","y":2},"response":[{"name":"200"}],"event":[{"listen":"test"}],"protocolProfileBehavior":{"disableCookies":true,"followRedirects":true}}"#;
    assert_eq!(json::to_string(&item.clone().into_value()), expected);

    // Nothing of the command before stays.
    curl("curl https://a.test").write_to(&mut item);
    let request = item.members().get("request").unwrap();
    for gone in ["header", "auth", "body"] {
        assert!(request.get(gone).is_none(), "{gone}");
    }
    assert_eq!(text(request, "method"), Some("GET"));
    let behavior = item.members().get("protocolProfileBehavior").unwrap();
    assert_eq!(json::to_string(behavior), r#"{"disableCookies":true}"#);

    // A request that was only a text, and a folder.
    let mut short =
        Item::from_value(parse(r#"{"name":"s","request":"https://old.test"}"#)).unwrap();
    curl("curl -X PUT https://a.test").write_to(&mut short);
    assert_eq!(
        (short.method().as_deref(), short.url_text().as_deref()),
        (Some("PUT"), Some("https://a.test"))
    );
    let folder = parse(r#"{"name":"f","item":[]}"#);
    let mut item = Item::from_value(folder.clone()).unwrap();
    curl("curl https://a.test").write_to(&mut item);
    assert_eq!(item.into_value(), folder);
}
