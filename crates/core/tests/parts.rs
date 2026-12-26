//! Editing the parts of a request keeps everything that the edit does not name.
#![allow(clippy::unwrap_used, clippy::panic)]

use api_core::json::{self, Value};
use api_core::model::{AuthKind, BodyMode, Item, Part, PartRow};

fn item(request: &str) -> Item {
    Item::parse(&format!(r#"{{"id":"1","name":"A","request":{request}}}"#)).unwrap()
}

fn request(item: &Item) -> String {
    json::to_string(item.members().get("request").unwrap())
}

fn texts(rows: &[PartRow]) -> Vec<(bool, &str, &str)> {
    rows.iter()
        .map(|row| (row.enabled, row.key.as_str(), row.value.as_str()))
        .collect()
}

const PARTS: [Part; 5] = [
    Part::Query,
    Part::Path,
    Part::Headers,
    Part::UrlEncoded,
    Part::FormData,
];

#[test]
fn reading_and_writing_the_same_rows_changes_nothing() {
    let forms = [
        r#""https://a.test/x?q=1&r""#,
        r#"{"url":"https://a.test/:id?a&b=","header":"A: 1\r\n//B: 2\nbad line"}"#,
        r#"{"url":{"raw":"https://a.test/:id?a=1"},"method":"GET"}"#,
        r#"{"url":{"raw":"x","host":["a","test"],"path":[":id"],"query":[{"key":"a","value":null,"z":1},"b=2",{"key":null,"value":"v","disabled":true}],"variable":[{"id":"id","value":7},{"key":"gone","value":"1"}]}}"#,
        r#"{"url":"","body":{"mode":"formdata","formdata":[{"key":"f","type":"file","src":["/a","/b"]},{"key":"g","type":"file","src":null},{"key":"t","value":true,"contentType":"x/y"}],"urlencoded":"a=1&b"}}"#,
        r#"{"url":"","body":null,"header":null}"#,
    ];
    for form in forms {
        let mut item = item(form);
        let before = item.to_json();
        for part in PARTS {
            let rows = item.rows(part);
            assert!(!item.set_rows(part, &rows).unwrap(), "{part:?} {form}");
        }
        let (mode, kind) = (item.body_mode(), item.auth_kind());
        item.set_body_mode(mode).unwrap();
        item.set_auth_kind(&kind, None).unwrap();
        assert_eq!(item.to_json(), before);
    }
}

#[test]
fn a_change_of_one_query_row_leaves_the_others_and_moves_the_address() {
    let mut item = item(
        r#"{"url":{"raw":"https://a.test/p?a&b=1%20&c=3","protocol":"https","host":["a","test"],"path":["p"],"query":[{"key":"a","value":null,"note":1},{"key":"off","value":"x","disabled":true},{"key":"b","value":"1%20","description":"d"},{"key":"c","value":"3"}]}}"#,
    );
    let mut rows = item.rows(Part::Query);
    assert_eq!(rows.len(), 4);
    rows[3].value = "4&5".to_owned();
    assert!(item.set_rows(Part::Query, &rows).unwrap());
    assert_eq!(
        item.url_text().unwrap(),
        "https://a.test/p?a&b=1%20&c=4%265"
    );
    let query = item
        .members()
        .get("request")
        .unwrap()
        .get("url")
        .unwrap()
        .get("query")
        .unwrap();
    let query = json::to_string(query);
    assert!(query.starts_with(
        r#"[{"key":"a","value":null,"note":1},{"key":"off","value":"x","disabled":true},{"key":"b","value":"1%20","description":"d"},"#
    ), "{query}");

    // Off: the row stays and leaves the address. On again: it is back in its place.
    rows = item.rows(Part::Query);
    rows[2].enabled = false;
    item.set_rows(Part::Query, &rows).unwrap();
    assert_eq!(item.url_text().unwrap(), "https://a.test/p?a&c=4%265");
    rows = item.rows(Part::Query);
    assert_eq!(rows[2].description, "d");
    rows[2].enabled = true;
    item.set_rows(Part::Query, &rows).unwrap();
    assert_eq!(
        item.url_text().unwrap(),
        "https://a.test/p?a&b=1%20&c=4%265"
    );

    // The last row gone: no `?` and no list.
    item.set_rows(Part::Query, &[]).unwrap();
    assert_eq!(item.url_text().unwrap(), "https://a.test/p");
    assert!(!request(&item).contains("query"));
}

#[test]
fn a_new_query_row_grows_with_the_typing() {
    let mut item = Item::new_request("1", "A");
    item.set_url("https://a.test").unwrap();
    item.set_rows(Part::Query, &[PartRow::new("q", "")])
        .unwrap();
    assert_eq!(item.url_text().unwrap(), "https://a.test?q");
    item.set_rows(Part::Query, &[PartRow::new("q", "1")])
        .unwrap();
    assert_eq!(item.url_text().unwrap(), "https://a.test?q=1");
    assert_eq!(texts(&item.rows(Part::Query)), [(true, "q", "1")]);
}

#[test]
fn an_address_that_is_a_text_stays_one_while_a_text_can_hold_the_rows() {
    let mut item = item(r#"{"url":"https://a.test/:id?a=1","method":"GET"}"#);
    let mut rows = item.rows(Part::Query);
    rows.push(PartRow::new("b", "2"));
    item.set_rows(Part::Query, &rows).unwrap();
    assert_eq!(
        request(&item),
        r#"{"url":"https://a.test/:id?a=1&b=2","method":"GET"}"#
    );

    rows = item.rows(Part::Query);
    rows[0].enabled = false;
    item.set_rows(Part::Query, &rows).unwrap();
    assert_eq!(item.url_text().unwrap(), "https://a.test/:id?b=2");
    assert_eq!(
        texts(&item.rows(Part::Query)),
        [(false, "a", "1"), (true, "b", "2")]
    );
}

#[test]
fn path_variables_follow_the_address_and_keep_rows_that_it_does_not_have() {
    let mut item = item(
        r#"{"url":{"raw":"https://a.test/:id/:name","protocol":"https","host":["a","test"],"path":[":id",":name"],"variable":[{"key":"old","value":"o"},{"key":"id","value":"1","type":"any"}]}}"#,
    );
    let mut rows = item.rows(Part::Path);
    assert_eq!(texts(&rows), [(true, "id", "1"), (true, "name", "")]);
    rows[1].value = "x y".to_owned();
    item.set_rows(Part::Path, &rows).unwrap();
    assert_eq!(item.url_text().unwrap(), "https://a.test/:id/:name");
    let text = request(&item);
    assert!(
        text.contains(r#"{"key":"id","value":"1","type":"any"}"#),
        "{text}"
    );
    assert!(text.contains(r#"{"key":"old","value":"o"}"#), "{text}");
    assert_eq!(
        texts(&item.rows(Part::Path)),
        [(true, "id", "1"), (true, "name", "x y")]
    );
}

#[test]
fn headers_as_one_text_become_a_list_only_when_they_change() {
    let mut item = item(r#"{"url":"a.test","header":"A: 1\n//B: 2"}"#);
    let mut rows = item.rows(Part::Headers);
    assert_eq!(texts(&rows), [(true, "A", "1"), (false, "B", "2")]);
    rows[1].enabled = true;
    item.set_rows(Part::Headers, &rows).unwrap();
    assert_eq!(
        request(&item),
        r#"{"url":"a.test","header":[{"key":"A","value":"1"},{"key":"B","value":"2"}]}"#
    );
}

#[test]
fn a_form_row_changes_between_text_and_file() {
    let mut item = item(
        r#"{"url":"","body":{"mode":"formdata","formdata":[{"key":"f","value":"v","type":"text","contentType":"a/b"}]}}"#,
    );
    let mut rows = item.rows(Part::FormData);
    rows[0].files = Some(vec!["/one".to_owned()]);
    item.set_rows(Part::FormData, &rows).unwrap();
    assert!(
        request(&item).contains(r#"[{"key":"f","type":"file","contentType":"a/b","src":"/one"}]"#),
        "{}",
        request(&item)
    );
    rows = item.rows(Part::FormData);
    rows[0].files = Some(vec!["/one".to_owned(), "/two".to_owned()]);
    item.set_rows(Part::FormData, &rows).unwrap();
    assert!(request(&item).contains(r#""src":["/one","/two"]"#));
    rows = item.rows(Part::FormData);
    rows[0].files = None;
    rows[0].value = "back".to_owned();
    item.set_rows(Part::FormData, &rows).unwrap();
    assert!(
        request(&item).contains(r#"{"key":"f","type":"text","contentType":"a/b","value":"back"}"#)
    );
}

#[test]
fn changing_the_kind_of_the_body_keeps_the_content_of_the_others() {
    let mut item = Item::new_request("1", "A");
    assert_eq!(item.body_mode(), BodyMode::None);
    item.set_body_mode(BodyMode::Raw).unwrap();
    item.set_body_mode(BodyMode::None).unwrap();
    assert!(
        !request(&item).contains("body"),
        "nothing was entered: {}",
        request(&item)
    );

    item.set_body_mode(BodyMode::Raw).unwrap();
    item.set_body_text("{}").unwrap();
    item.set_body_language("json").unwrap();
    item.set_body_mode(BodyMode::GraphQl).unwrap();
    item.set_graphql_query("{ a }").unwrap();
    item.set_graphql_variables("{\"x\":1}").unwrap();
    item.set_body_mode(BodyMode::Binary).unwrap();
    item.set_body_file(Some("/file")).unwrap();
    item.set_body_mode(BodyMode::None).unwrap();
    assert_eq!(item.body_mode(), BodyMode::None);
    item.set_body_mode(BodyMode::Raw).unwrap();
    assert_eq!(
        (item.body_text().as_str(), item.body_language().as_deref()),
        ("{}", Some("json"))
    );
    assert_eq!(item.graphql_query(), "{ a }");
    assert_eq!(item.graphql_variables(), "{\"x\":1}");
    assert_eq!(item.body_file().as_deref(), Some("/file"));
    assert!(!request(&item).contains("disabled"));
}

#[test]
fn the_type_of_the_authorization_takes_its_values_along() {
    let mut item = item(
        r#"{"url":"","auth":{"type":"basic","basic":[{"key":"username","value":"u","type":"string"},{"key":"password","value":{"$secret":"s1"},"type":"string"}]}}"#,
    );
    assert_eq!(item.auth_kind(), AuthKind::Of("basic".to_owned()));
    let bearer = AuthKind::Of("bearer".to_owned());
    let (kind, block) = item.set_auth_kind(&bearer, None).unwrap().unwrap();
    assert_eq!(kind, "basic");
    assert!(
        !item.to_json().contains("s1"),
        "an export must not hold a hidden password"
    );
    item.set_auth_param("bearer", "token", Value::string("t"))
        .unwrap();
    assert_eq!(
        item.auth_param("bearer", "token").unwrap().as_str(),
        Some("t")
    );
    let taken = item
        .set_auth_kind(&AuthKind::Of(kind), Some(block))
        .unwrap()
        .unwrap();
    assert_eq!(taken.0, "bearer");
    assert!(
        item.auth_param("basic", "password")
            .unwrap()
            .get("$secret")
            .is_some()
    );

    item.set_auth_kind(&AuthKind::None, None).unwrap();
    assert_eq!(request(&item), r#"{"url":"","auth":{"type":"noauth"}}"#);
    item.set_auth_kind(&AuthKind::Inherit, None).unwrap();
    assert_eq!(request(&item), r#"{"url":""}"#);
}

#[test]
fn the_form_of_an_old_authorization_block_stays() {
    let mut item =
        item(r#"{"url":"","auth":{"type":"basic","basic":{"username":"u","password":"p"}}}"#);
    item.set_auth_param("basic", "username", Value::string("v"))
        .unwrap();
    assert_eq!(
        request(&item),
        r#"{"url":"","auth":{"type":"basic","basic":{"username":"v","password":"p"}}}"#
    );
}

#[test]
fn a_setting_of_the_request_comes_and_goes() {
    let mut item = Item::new_request("1", "A");
    let before = item.to_json();
    item.set_behavior("strictSSL", Some(Value::Bool(false)));
    item.set_behavior("followRedirects", Some(Value::Bool(true)));
    assert_eq!(item.behavior("strictSSL").unwrap().as_bool(), Some(false));
    item.set_behavior("strictSSL", None);
    item.set_behavior("followRedirects", None);
    item.set_behavior("followRedirects", None);
    assert_eq!(item.to_json(), before);
}

/// Random edits of a table: what is written is what is read again, the address says the
/// rows that are on, and rows that were not touched keep their unknown fields.
#[test]
fn random_edits_come_back_as_they_were_made() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let words = [
        "", "a", "b", "a b", "{{v}}", "{{v", "ü", "x=y", "&", "#", "%20", ":id", "//", "\n",
    ];
    for round in 0..20_000 {
        let part = PARTS[next(PARTS.len())];
        let mut item = item(if next(2) == 0 {
            r#"{"url":"https://a.test/:id/:b?k=1&k=2&n"}"#
        } else {
            r#"{"url":{"raw":"https://a.test/:id/:b?k=1","protocol":"https","host":["a","test"],"path":[":id",":b"],"query":[{"key":"k","value":"1","u":9},{"key":"off","value":"2","disabled":true,"u":8}],"variable":[{"key":"id","value":"5","u":7}]},"header":[{"key":"H","value":"1","u":6}],"body":{"mode":"urlencoded","urlencoded":[{"key":"e","value":"1","u":5}],"formdata":[{"key":"f","value":"1","type":"text","u":4}]}}"#
        });
        for _ in 0..next(4) + 1 {
            let mut rows = item.rows(part);
            match next(5) {
                0 if part != Part::Path => {
                    rows.push(PartRow::new(words[next(14)], words[next(14)]))
                }
                1 if part != Part::Path && !rows.is_empty() => {
                    rows.remove(next(rows.len()));
                }
                2 if part != Part::Path && !rows.is_empty() => {
                    let at = next(rows.len());
                    rows[at].enabled = !rows[at].enabled;
                }
                3 if part != Part::Path && rows.len() > 1 => rows.swap(0, 1),
                _ if !rows.is_empty() => {
                    let at = next(rows.len());
                    rows[at].value = words[next(14)].to_owned();
                    rows[at].description = words[next(14)].to_owned();
                }
                _ => {}
            }
            item.set_rows(part, &rows).unwrap();
            let again = item.rows(part);
            assert_eq!(
                rows.len(),
                again.len(),
                "round {round} {part:?} {}",
                request(&item)
            );
            for (row, again) in rows.iter().zip(&again) {
                let same = row.enabled == again.enabled
                    && row.description == again.description
                    && (part == Part::Query || (row.key == again.key && row.value == again.value));
                assert!(same, "round {round} {part:?} {}", request(&item));
                let unknown = |row: &PartRow| row.origin.as_ref().and_then(|o| o.get("u").cloned());
                assert_eq!(unknown(row), unknown(again), "round {round} {part:?}");
            }
            // Written once more, the document stays.
            let text = item.to_json();
            assert!(!item.set_rows(part, &again).unwrap());
            assert_eq!(item.to_json(), text);
            assert_eq!(Item::parse(&text).unwrap().rows(part).len(), again.len());
        }
    }
}

#[test]
fn an_attribute_can_be_taken_away_in_both_forms() {
    let mut rows = item(
        r#"{"url":"","auth":{"type":"oauth2","oauth2":[{"key":"accessToken","value":"a"},{"key":"scope","value":"s"},{"key":"accessToken","value":"b"}]}}"#,
    );
    assert!(rows.remove_auth_param("oauth2", "accessToken").unwrap());
    assert!(!rows.remove_auth_param("oauth2", "accessToken").unwrap());
    assert_eq!(
        request(&rows),
        r#"{"url":"","auth":{"type":"oauth2","oauth2":[{"key":"scope","value":"s"}]}}"#
    );
    let mut members =
        item(r#"{"url":"","auth":{"type":"oauth2","oauth2":{"accessToken":"a","scope":"s"}}}"#);
    assert!(members.remove_auth_param("oauth2", "accessToken").unwrap());
    assert_eq!(
        request(&members),
        r#"{"url":"","auth":{"type":"oauth2","oauth2":{"scope":"s"}}}"#
    );
    // Looking for one in a request without an authorization makes none.
    let mut none = item(r#"{"url":""}"#);
    assert!(!none.remove_auth_param("oauth2", "accessToken").unwrap());
    assert_eq!(request(&none), r#"{"url":""}"#);
}
