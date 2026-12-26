#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Addresses that go on from what is typed in the URL field.

mod common;

use std::time::Instant;

use api_store::addresses::find;
use api_store::{Address, trash};
use common::generate::collection;
use common::{database, import, node_id, vault};
use rusqlite::{Connection, params};

const SHOP: &str = r#"{
  "info": {"name": "Shop", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
  "item": [
    {"name": "Orders", "request": {"method": "GET", "url": {"raw": "{{base}}/orders?page=1", "host": ["{{base}}"], "path": ["orders"], "query": [{"key": "page", "value": "1"}]}}},
    {"name": "Same address", "request": {"method": "POST", "url": "{{base}}/orders?page=1"}},
    {"name": "Status", "request": {"method": "GET", "url": "https://Status.example.com/api"}},
    {"name": "Empty", "request": {"method": "GET", "url": ""}},
    {"name": "Old", "item": [
      {"name": "Deep", "request": {"method": "GET", "url": "https://old.example.com/deep"}}
    ]}
  ]
}"#;

fn send(conn: &Connection, workspace: &str, at: i64, doc: &str) {
    conn.execute(
        "INSERT INTO history(id, workspace_id, at, method, url_display, outcome, doc, script_trust)
         VALUES (?1, ?2, ?3, 'GET', 'https://filled.example.com/', 'completed', ?4, 'trusted')",
        params![format!("h{at}"), workspace, at, doc],
    )
    .unwrap();
}

fn request(url: &str) -> String {
    with_body(url, "")
}

fn with_body(url: &str, body: &str) -> String {
    format!(
        r#"{{"request": {{"url": {{"raw": "{url}"}}, "body": {{"mode": "raw", "raw": "{body}"}}}}}}"#
    )
}

fn urls(found: &[Address]) -> Vec<&str> {
    found.iter().map(|address| &*address.url).collect()
}

#[test]
fn addresses_come_from_collections_and_from_the_history_as_they_were_typed() {
    let (_dir, mut conn, workspace) = database();
    import(&mut conn, &workspace, SHOP, &vault());
    let later = i64::MAX / 2;
    send(
        &conn,
        &workspace,
        later,
        &request("https://{{host}}/orders/7"),
    );
    send(
        &conn,
        &workspace,
        later + 1,
        &request("https://{{host}}/orders/8"),
    );
    send(
        &conn,
        &workspace,
        later + 2,
        &request("https://{{host}}/orders/7"),
    );
    let find = |text: &str| find(&conn, &workspace, text, 8).unwrap();

    // The newest first, and every address once. Nothing of what was filled in.
    let found = find("ORDERS");
    assert_eq!(
        urls(&found),
        [
            "https://{{host}}/orders/7",
            "https://{{host}}/orders/8",
            "{{base}}/orders?page=1"
        ]
    );
    assert_eq!(found[0].request, None);
    assert!(found[2].request.is_some());
    assert!(find("filled").is_empty());

    // What starts with the text comes first, also without the scheme and in other letters.
    assert_eq!(urls(&find("status.")), ["https://Status.example.com/api"]);
    assert_eq!(urls(&find("{{b")), ["{{base}}/orders?page=1"]);
    assert_eq!(urls(&find("old.ex")), ["https://old.example.com/deep"]);
    // A text that is there already is no help, and neither is one of only spaces.
    assert!(find("https://old.example.com/deep").is_empty());
    assert!(find("  ").is_empty());
    // Signs that mean something in SQL are only text.
    for odd in ["%", "_rder", "' OR 1=1 --", "\"", "\0", "*"] {
        assert!(find(odd).is_empty(), "{odd:?}");
    }
}

#[test]
fn deleted_requests_other_workspaces_and_damaged_entries_give_nothing() {
    let (_dir, mut conn, workspace) = database();
    import(&mut conn, &workspace, SHOP, &vault());
    send(&conn, &workspace, 1, "{not json");
    send(&conn, &workspace, 2, "[]");
    let big = with_body("https://big.example.com/", &"x".repeat(70_000));
    send(&conn, &workspace, 3, &big);
    let ask = |conn: &Connection, text: &str| find(conn, &workspace, text, 8).unwrap();
    assert!(ask(&conn, "big.example").is_empty());
    assert_eq!(ask(&conn, "example.com").len(), 2);

    // The folder is deleted, and with it what lies in it.
    let folder = node_id(&conn, "Old");
    let tx = conn.transaction().unwrap();
    trash::delete_node(&tx, &folder).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        urls(&ask(&conn, "example.com")),
        ["https://Status.example.com/api"]
    );
    assert!(find(&conn, "another", "example.com", 8).unwrap().is_empty());
}

/// Run by hand in release: the time of one letter with 10,000 requests and a full history.
#[test]
#[ignore = "a measurement"]
fn the_time_of_a_letter() {
    let (_dir, mut conn, workspace) = database();
    import(
        &mut conn,
        &workspace,
        &collection("Big", 10_000, 100),
        &vault(),
    );
    for at in 0..1_000 {
        let url = format!("https://h.example.com/{at}");
        let doc = with_body(&url, &"y".repeat(20_000));
        send(&conn, &workspace, at, &doc);
    }
    for text in ["h", "https://", "example.com/orders/12", "nothing like it"] {
        let begin = Instant::now();
        let found = find(&conn, &workspace, text, 8).unwrap().len();
        println!("{text:?}: {found} in {:?}", begin.elapsed());
    }
}
