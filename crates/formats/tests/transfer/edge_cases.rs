//! The cases of data model section 15. Each one goes in, through the tables of the store, and
//! out again without a change.

use std::time::Instant;

use api_core::json;
use api_formats::export::{Export, ExportKind};
use api_formats::import::Content;

use crate::round_trip::{EVERYTHING, assert_unchanged, assert_unchanged_as};
use crate::{collection, read, v2_0, v2_1};

fn items(items: &str) {
    assert_unchanged(&v2_1("", items));
}

#[test]
fn unknown_members_stay_at_every_level() {
    items(
        r#"[{"x":1,"name":"F","item":[{"y":[],"request":{"z":{"a":null},"url":{"raw":"u","w":1},"header":[{"key":"a","value":"b","v":true}],"body":{"mode":"raw","raw":"","u":0}},"response":[{"t":{},"name":"200","cookie":[{"s":1}]}],"event":[{"listen":"test","script":{"r":1,"exec":[]}}]}],"after":2}]"#,
    );
    assert_unchanged(&v2_1(
        r#""x":{"deep":[1,{"y":null}]},"variable":[{"key":"a","value":"b","z":1}],"event":[{"q":1}],"protocolProfileBehavior":{"new":true},"#,
        "[]",
    ));
}

#[test]
fn null_is_not_the_same_as_missing() {
    items(
        r#"[{"name":"a","request":{"url":"u","auth":null,"body":null,"description":null,"header":null},"response":null,"event":null}]"#,
    );
    items(r#"[{"name":"a","request":{"url":"u"}}]"#);
    items(r#"[{"name":null,"request":null},{"item":null},{"name":"f","item":[],"auth":null}]"#);
}

#[test]
fn short_forms_stay_short() {
    items(r#"[{"name":"a","request":"https://a.test/x"},{"request":""}]"#);
    items(r#"[{"request":{"url":"u"},"event":[{"listen":"test","script":{"exec":"one\ntext"}}]}]"#);
    items(r#"[{"request":{"url":"u","header":"A: b\r\nC: d"}}]"#);
    items(r#"[{"request":{"url":{"raw":"https://a.test/only/raw?x=1"}}}]"#);
    items(r#"[{"request":{"url":{"host":"a.test","path":"x/y","query":"a=b"}}}]"#);
}

#[test]
fn names_can_be_missing() {
    items(r#"[{"request":{"url":"u"}},{"item":[{}]},{}]"#);
    assert_unchanged(&v2_1(
        r#""variable":[{"value":"no key"},{"id":"only id"},{}],"#,
        "[]",
    ));
}

#[test]
fn numbers_and_keys_keep_their_text() {
    items(
        r#"[{"a":1E5,"b":1.0,"c":-0,"d":1234567890123456789012345,"e":1e-7,"f":100000000000000000000000.5}]"#,
    );
    // JavaScript would move the numbers to the front, and drop the first of two equal keys.
    items(r#"[{"z":1,"10":2,"2":3,"a":4,"a":5,"":6,"name":"x","name":"y"}]"#);
    items(r#"[{"name":"\ud800 lone \udfff","request":{"url":"\u0000\u001f\u007f"}}]"#);
}

/// Names that mean something in JavaScript or in our own tables are plain text in a file.
#[test]
fn special_names_and_objects_are_only_data() {
    const ODD: [&str; 6] = [
        r#"{"$secret":"01890000-0000-7000-8000-000000000000"}"#,
        r#"{"$secret":{"$secret":""}}"#,
        r#"{"__proto__":{"polluted":true},"constructor":{"prototype":1},"toString":null}"#,
        r#"{"$ref":"x","$$typeof":1,"hasOwnProperty":"y"}"#,
        r#"[{"$secret":1}]"#,
        "1e999999999",
    ];
    for odd in ODD {
        for settings in [
            format!(r#"[{{"key":"password","value":{odd}}},{{"key":"username","value":{odd}}}]"#),
            format!(r#"{{"password":{odd},"__proto__":{odd}}}"#),
            odd.to_owned(),
        ] {
            assert_unchanged(&v2_1(
                &format!(
                    r#""__proto__":{odd},"auth":{{"type":"basic","basic":{settings}}},"variable":[{{"key":"__proto__","value":{odd},"type":"secret"}},{{"key":"$secret","value":{odd}}}],"#
                ),
                &format!(
                    r#"[{{"$secret":{odd},"request":{{"auth":{{"type":"basic","basic":{settings}}},"url":{odd},"header":{odd},"body":{{"mode":"raw","raw":{odd}}}}},"response":[{{"code":{odd},"cookie":[{{"key":"a","value":{odd}}}]}}]}}]"#
                ),
            ));
        }
        let text = format!(
            r#"{{"_postman_variable_scope":"globals","__proto__":{odd},"values":[{{"key":"constructor","value":{odd},"type":"secret"}}]}}"#
        );
        let Content::Variables(file) = read(&text).unwrap().content else {
            panic!("no globals")
        };
        assert_eq!(json::to_string(&file.into_value()), text);
    }
}

/// Everything that is done with a file takes time in proportion to its size, also when an object
/// has as many members as a file may have, or the same one again and again.
#[test]
fn a_million_members_are_read() {
    let many = |member: &dyn Fn(usize) -> String| {
        let members: Vec<String> = (0..1_000_000).map(member).collect();
        members.join(",")
    };
    let different = many(&|n| format!(r#""k{n}":"{{{{v}}}}""#));
    let same = many(&|n| format!(r#""value":{n}"#));
    let started = Instant::now();
    for text in [
        v2_1(&format!("{different},"), "[]"),
        v2_1(
            &format!(r#""auth":{{"type":"new","new":{{{different}}}}},"#),
            &format!(r#"[{{"request":{{"url":{{{different}}}}}}}]"#),
        ),
        v2_1(
            &format!(r#""variable":[{{"key":"a","type":"secret",{same}}}],"#),
            "[]",
        ),
    ] {
        let file = collection(&text);
        file.preview(&Default::default());
        let export = Export::new(ExportKind::Collection, file.into_doc(), &[]);
        assert_eq!(
            export.into_text(EVERYTHING).matches(':').count(),
            text.matches(':').count()
        );
    }
    // About a second. With a search for every member it would be hours.
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

#[test]
fn deep_documents_are_read() {
    // Deeper than 128, where serde_json stops.
    let deep =
        |levels: usize| format!(r#"[{{"x":{}1{}}}]"#, "[".repeat(levels), "]".repeat(levels));
    items(&deep(200));
    items(&deep(990));
    assert!(read(&v2_1("", &deep(1_000))).is_err());
    let folders =
        |levels: usize| format!("{}[]{}", r#"[{"item":"#.repeat(levels), "}]".repeat(levels));
    items(&folders(450));
}

#[test]
fn files_of_format_2_0_become_2_1() {
    let old = r#"{"type":"basic","basic":{"username":"u","password":"p"}}"#;
    let new = r#"{"type":"basic","basic":[{"key":"username","value":"u","type":"string"},{"key":"password","value":"p","type":"string"}]}"#;
    let file = |auth: &str, make: fn(&str, &str) -> String| {
        make(
            &format!(r#""auth":{auth},"extra":1E1,"#),
            &format!(
                r#"[{{"name":"F","auth":{auth},"item":[{{"request":{{"auth":{auth},"url":"u"}},"response":[{{"originalRequest":{{"auth":{auth}}},"auth":{{"basic":{{}}}}}}]}}]}}]"#
            ),
        )
    };
    assert_unchanged_as(&file(old, v2_0), &file(new, v2_1));
}

#[test]
fn form_files_without_a_location_stay() {
    items(
        r#"[{"request":{"url":"u","body":{"mode":"formdata","formdata":[{"key":"a","type":"file","src":""},{"key":"b","type":"file","src":null},{"key":"c","type":"file","src":[]},{"key":"d","type":"file"},{"key":"e","type":"file","src":["/x","/y"]}]}}}]"#,
    );
    items(
        r#"[{"request":{"url":"u","body":{"mode":"file","file":{"src":"/x","content":"AA=="}}}}]"#,
    );
}

#[test]
fn unusual_authorizations_stay() {
    items(
        r#"[{"request":{"url":"u","auth":{"type":"jwt","jwt":[{"key":"payload","value":"{}","type":"string"},{"key":"secret","value":"s"}]}}},{"request":{"url":"u","auth":{"type":"asap","asap":[{"key":"privateKey","value":"k"}]}}},{"request":{"url":"u","auth":{"type":"from-the-future","from-the-future":{"a":{"b":1}}}}},{"request":{"url":"u","auth":{"type":"noauth","noauth":[],"basic":[{"key":"password","value":"old"}]}}}]"#,
    );
}

#[test]
fn unusual_variables_stay() {
    assert_unchanged(&v2_1(
        r#""variable":[{"key":"a","value":"1"},{"key":"a","value":"2"},{"key":"b","value":"3","disabled":true},{"key":"c","value":"false","type":"boolean"},{"key":"d","value":4.0,"type":"number"},{"key":"e","value":{"x":1},"type":"any"},{"key":"f","value":"s","type":"secret"},{"key":"g"},{"key":"h","value":null,"enabled":null}],"#,
        "[]",
    ));
}

/// The text of a variable that doubles itself in every round is short, so the file is fine. The
/// preview has to come back anyway.
#[test]
fn variables_that_grow_do_not_stop_the_import() {
    let rows: Vec<String> = (0..60)
        .map(|n| {
            format!(
                r#"{{"key":"v{n}","value":"{{{{v{next}}}}}{{{{v{next}}}}}"}}"#,
                next = n + 1
            )
        })
        .collect();
    let text = v2_1(
        &format!(
            r#""variable":[{},{{"key":"loop","value":"{{{{loop}}}}{{{{loop}}}}"}}],"#,
            rows.join(",")
        ),
        r#"[{"request":{"url":"https://a.test/{{v0}}","header":[{"key":"a","value":"{{loop}} {{token}}"}]}}]"#,
    );
    assert_unchanged(&text);
    let preview = collection(&text).preview(&Default::default());
    assert!(!preview.used_variables_complete);
    let names: Vec<&str> = preview.used_variables[0]
        .variables
        .iter()
        .map(|v| &*v.name)
        .collect();
    assert!(names.contains(&"token"), "{names:?}");
}

#[test]
fn a_collection_with_scripts_at_three_levels_stays() {
    let events = |name: &str| {
        format!(
            r#""event":[{{"listen":"prerequest","script":{{"id":"{name}","type":"text/javascript","exec":["console.log('{name}');",""]}}}},{{"listen":"test","disabled":true,"script":{{"exec":"x"}}}}]"#
        )
    };
    let text = v2_1(
        &format!("{},", events("collection")),
        &format!(
            r#"[{{"name":"one",{},"item":[{{"name":"two",{},"item":[{{"name":"three",{},"request":{{"url":"u"}}}}]}}]}}]"#,
            events("one"),
            events("two"),
            events("three")
        ),
    );
    assert_unchanged(&text);
    assert_eq!(collection(&text).preview(&Default::default()).scripts, 4);
}

#[test]
fn a_collection_of_2000_requests_stays() {
    let request = |n: usize| {
        format!(
            r#"{{"name":"Request {n}","id":"{n}","request":{{"method":"POST","header":[{{"key":"Accept","value":"application/json"}}],"url":{{"raw":"{{{{base}}}}/items/{n}?page=1","host":["{{{{base}}}}"],"path":["items","{n}"],"query":[{{"key":"page","value":"1"}}]}},"body":{{"mode":"raw","raw":"{{\"n\":{n}}}"}}}},"response":[{{"name":"200 OK","code":200,"body":"[]"}}]}}"#
        )
    };
    let folder = |n: usize| {
        let inside: Vec<String> = (0..100).map(|i| request(n * 100 + i)).collect();
        format!(r#"{{"name":"Folder {n}","item":[{}]}}"#, inside.join(","))
    };
    let folders: Vec<String> = (0..20).map(folder).collect();
    let text = v2_1("", &format!("[{}]", folders.join(",")));
    assert_unchanged(&text);
    let preview = collection(&text).preview(&Default::default());
    assert_eq!(
        (preview.folders, preview.requests, preview.examples),
        (20, 2_000, 2_000)
    );
    assert_eq!(preview.used_variables.len(), 1);
    assert_eq!(preview.used_variables[0].variables[0].requests, 2_000);
    assert!(json::parse(&text).is_ok());
}
