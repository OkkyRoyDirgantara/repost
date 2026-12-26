mod common;

use common::{database, export, import, node_id, vault};
use json_tree::{Value, parse, to_string};
use store::drafts::Trust;
use store::secrets::SecretError;
use store::{StoreError, collection, db, search, trash};

fn v21(item: &str) -> String {
    format!(
        r#"{{"info":{{"name":"C","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}},"item":{item}}}"#
    )
}

/// Import, then export without changes: the same tree.
fn round_trip(text: &str) {
    let (_dir, mut conn, workspace) = database();
    let vault = vault();
    let id = import(&mut conn, &workspace, text, &vault);
    let back = export(&conn, &id, &vault);
    assert!(
        back == parse(text).unwrap(),
        "changed:\n{text}\n{}",
        to_string(&back)
    );
    assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
}

/// The files of data-model.md section 15.
#[test]
fn unusual_documents_survive_the_database() {
    for item in [
        r#"[]"#,
        r#"[{}]"#,
        r#"[{"request":"https://a.b/c"}]"#,
        r#"[{"request":null,"response":null},{"response":[]},{"response":[null,1]},{"item":[]},{"item":null}]"#,
        // Unknown fields at every level, numbers and keys that others change.
        r#"[{"x":1E5,"name":"F","item":[{"y":[1.0,-0,1234567890123456789012345],"request":{"url":{"raw":"u","z":{}},"2":0,"1":0},"response":[{"q":"\ud800","code":2e2}]}],"after":true}]"#,
        r#"[{"name":"a","name":"b","request":{"method":"GET","auth":null},"event":[{"script":{"exec":"one text"}}]}]"#,
        r#"[{"item":["kept as it is"],"item":[{"request":"u"}],"item2":[]}]"#,
        r#"[{"request":{"body":{"mode":"formdata","formdata":[{"key":"f","src":""},{"src":null},{"src":[]},{}]}}}]"#,
        r#"[{"request":{"url":{"host":"h","path":"p"},"header":"A: b","description":{"content":"d","type":"text/markdown"}}}]"#,
        // Secrets of every form, references, empty values and unknown kinds.
        r#"[{"request":{"auth":{"type":"basic","basic":[{"key":"password","value":"p\ud83d","type":"string"},{"key":"username","value":"u"}],"bearer":[{"key":"token","value":"{{token}}"}],"jwt":[{"key":"secret","value":12.50}],"asap":[{"key":"privateKey","value":""}],"other":[{"key":"password","value":"plain"}]}}}]"#,
        r#"[{"auth":{"type":"oauth2","oauth2":[{"key":"tokenRequestParams","value":[{"key":"a","value":"s1","enabled":true}]},{"key":"clientSecret","value":{"$secret":"from the file"}}]},"item":[]}]"#,
        r#"[{"auth":{"type":"basic","basic":{"password":"v2.0 form","username":"u"}},"item":[]}]"#,
        r#"[{"request":{"auth":{"bearer":[{"key":"token","value":"first","value":"second"}]},"auth":null},"response":[{"originalRequest":{"auth":{"apikey":[{"key":"value","value":"k"}]}}}]}]"#,
    ] {
        round_trip(&v21(item));
    }
    round_trip(
        r#"{"item":[{"request":"u"}],"info":{"name":""},"variable":[{"id":"only id"},{"key":"s","value":"x","type":"secret","disabled":true},{"key":"e","value":"","type":"secret"},{"type":"boolean","value":"false"},{"type":"secret","value":42}],"auth":{"type":"noauth"}}"#,
    );
    round_trip(r#"{"variable":[1,null],"item":[],"info":{"name":"n","schema":7}}"#);
    // Folders 450 levels deep, close to what the depth limit of the parser allows.
    round_trip(&v21(&format!(
        "{}[]{}",
        r#"[{"item":"#.repeat(450),
        "}]".repeat(450)
    )));
}

#[test]
fn official_files_survive_the_database() {
    let mut files = Vec::new();
    let mut open = vec![
        common::spike_dir().join("corpus/newman"),
        common::spike_dir().join("corpus/schemas"),
    ];
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(&dir).expect("run scripts/fetch-fixtures.sh first") {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path)
            } else if path.extension().is_some_and(|e| e == "json") {
                files.push(path)
            }
        }
    }
    let (_dir, mut conn, workspace) = database();
    let vault = vault();
    let (mut done, mut secrets_before) = (0, 0i64);
    for path in files {
        let Ok(tree) = json_tree::from_bytes(&std::fs::read(&path).unwrap()) else {
            continue;
        };
        if tree.get("info").is_none() || tree.get("item").is_none() {
            continue;
        }
        let id = import(&mut conn, &workspace, &to_string(&tree), &vault);
        assert!(
            export(&conn, &id, &vault) == tree,
            "{} changed",
            path.display()
        );
        done += 1;
        secrets_before = conn
            .query_row("SELECT count(*) FROM secret", [], |r| r.get(0))
            .unwrap();
    }
    assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
    let nodes: i64 = conn
        .query_row("SELECT count(*) FROM node", [], |r| r.get(0))
        .unwrap();
    println!("{done} collections, {nodes} items, {secrets_before} secrets");
    assert!(done > 150, "{done}");
}

#[test]
fn schema_domain_is_corrected_on_export() {
    let (_dir, mut conn, workspace) = database();
    let vault = vault();
    let id = import(
        &mut conn,
        &workspace,
        r#"{"info":{"name":"n","schema":"https://schema.postman.com/json/collection/v2.1.0/collection.json"},"item":[]}"#,
        &vault,
    );
    let text = to_string(&export(&conn, &id, &vault));
    assert!(
        text.contains("https://schema.getpostman.com/json/collection/v2.1.0/"),
        "{text}"
    );
}

#[test]
fn bad_files_are_refused_with_their_place_and_leave_nothing() {
    let (_dir, conn, _) = database();
    let vault = vault();
    for (text, path) in [
        (r#"[]"#, "info.name"),
        (r#"{"info":{"name":"n"}}"#, "item"),
        (
            r#"{"info":{"name":"n"},"item":[{"item":[{},3]}]}"#,
            "item[0].item[1]",
        ),
    ] {
        match collection::split(parse(text).unwrap(), &|v| vault.seal(v)) {
            Err(StoreError::Import { path: at, .. }) => assert_eq!(at, path),
            _ => panic!("{text}"),
        }
    }
    // While the key is locked, a file with secrets is refused, others are fine.
    let locked = |_: &Value| Err(SecretError::Locked);
    let secret = v21(r#"[{"request":{"auth":{"bearer":[{"key":"token","value":"x"}]}}}]"#);
    assert!(matches!(
        collection::split(parse(&secret).unwrap(), &locked),
        Err(StoreError::Secret(SecretError::Locked))
    ));
    assert!(collection::split(parse(&v21("[{}]")).unwrap(), &locked).is_ok());
    assert_eq!(
        conn.query_row("SELECT count(*) FROM collection", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

/// NFR-10: no secret is readable in any file of the data folder.
#[test]
fn secrets_are_not_plain_text_on_disk() {
    let (dir, mut conn, workspace) = database();
    let text = r#"{"info":{"name":"n"},"auth":{"bearer":[{"key":"token","value":"PLAIN-root"}]},"variable":[{"key":"v","type":"secret","value":"PLAIN-variable"}],
        "item":[{"item":[{"request":{"auth":{"basic":[{"key":"password","value":"PLAIN-dup1","value":"PLAIN-dup2"}]},"auth":{"oauth2":[{"key":"authRequestParams","value":[{"value":"PLAIN-param"}]}]}},"response":[{"originalRequest":{"auth":{"hawk":[{"key":"authKey","value":"PLAIN-example"}]}}}]}],"auth":{"awsv4":{"secretKey":"PLAIN-v20"}}}]}"#;
    import(&mut conn, &workspace, text, &vault());
    let found = || {
        std::fs::read_dir(dir.path()).unwrap().any(|f| {
            std::fs::read(f.unwrap().path())
                .unwrap()
                .windows(6)
                .any(|w| w == b"PLAIN-")
        })
    };
    assert_eq!(
        conn.query_row("SELECT count(*) FROM secret", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        7
    );
    assert!(!found());
    assert!(db::truncate_log(&conn).unwrap());
    drop(conn);
    assert!(!found());
}

fn names(conn: &rusqlite::Connection, workspace: &str, text: &str) -> Vec<String> {
    let mut found: Vec<_> = search::find(conn, workspace, text, 50)
        .unwrap()
        .into_iter()
        .filter_map(|h| h.name)
        .collect();
    found.sort();
    found
}

const TREE: &str = r#"{"info":{"name":"Shop"},"item":[
    {"name":"Orders","description":"everything about orders","item":[
        {"name":"List orders","request":{"method":"GET","url":"{{base}}/v1/orders?limit=10"}},
        {"name":"Inner","item":[{"name":"getOrderById","request":{"url":{"raw":"{{base}}/v1/orders/:id"},"description":{"content":"Returns **one** order"}}}]}]},
    {"name":"Login","request":{"method":"POST","url":{"host":["auth","example","com"],"path":["login"]}}},
    {"name":"Größe 你好","request":"https://example.com/x"}]}"#;

#[test]
fn search_finds_words_by_their_start() {
    let (_dir, mut conn, workspace) = database();
    import(&mut conn, &workspace, TREE, &vault());
    let find = |text| names(&conn, &workspace, text);
    assert_eq!(find("list ord"), ["List orders"]);
    assert_eq!(find("limit"), ["List orders"]);
    assert_eq!(find("returns one"), ["getOrderById"]);
    assert_eq!(find("example.com"), ["Größe 你好", "Login"]);
    assert_eq!(find("grosse"), Vec::<String>::new());
    // Accents are ignored, the German sharp s is not changed.
    assert_eq!(find("große"), ["Größe 你好"]);
    assert_eq!(find("größe"), ["Größe 你好"]);
    assert_eq!(find("grö"), ["Größe 你好"]);
    // A word inside another word is not found: the index only knows starts.
    assert_eq!(find("OrderById"), Vec::<String>::new());
    // Text that means something in FTS5 or SQL is only text here.
    for odd in [
        "\"",
        "* OR",
        "name:login",
        "NEAR(",
        "a\"b",
        "-",
        "'; DROP TABLE node;--",
        "\0",
        "",
        "^{{base}}",
    ] {
        let _ = find(odd);
    }
    assert_eq!(find("{{base}}"), ["List orders", "getOrderById"]);
    // Other workspaces see nothing.
    assert!(names(&conn, "other", "login").is_empty());
}

#[test]
fn delete_and_undo() {
    let (_dir, mut conn, workspace) = database();
    let vault = vault();
    let collection = import(&mut conn, &workspace, TREE, &vault);
    let before = export(&conn, &collection, &vault);
    let id = |name: &str| node_id(&conn, name);
    let (orders, list, by_id) = (id("Orders"), id("List orders"), id("getOrderById"));

    // A request that was deleted first stays deleted after Undo on its folder.
    let tx = conn.transaction().unwrap();
    trash::delete_node(&tx, &list).unwrap();
    trash::delete_node(&tx, &orders).unwrap();
    tx.commit().unwrap();
    assert!(names(&conn, &workspace, "order").is_empty());
    assert!(matches!(
        trash::delete_node(&conn.transaction().unwrap(), &by_id),
        Err(StoreError::NotFound(_))
    ));
    assert_eq!(
        export(&conn, &collection, &vault)
            .get("item")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let tx = conn.transaction().unwrap();
    assert_eq!(
        trash::restore_node(&tx, &orders).unwrap(),
        trash::RestoredTo::SamePlace
    );
    tx.commit().unwrap();
    assert_eq!(
        names(&conn, &workspace, "order"),
        ["Orders", "getOrderById"]
    );
    let tx = conn.transaction().unwrap();
    trash::restore_node(&tx, &list).unwrap();
    tx.commit().unwrap();
    assert!(
        export(&conn, &collection, &vault) == before,
        "Undo gives back the same document"
    );

    // The folder is gone when the request comes back: it moves to the top and
    // keeps the untrusted mark of the old folder.
    conn.execute(
        "UPDATE node SET script_trust = 'untrusted' WHERE id = ?1",
        [&orders],
    )
    .unwrap();
    let tx = conn.transaction().unwrap();
    trash::delete_node(&tx, &by_id).unwrap();
    trash::delete_node(&tx, &orders).unwrap();
    assert_eq!(
        trash::restore_node(&tx, &by_id).unwrap(),
        trash::RestoredTo::CollectionRoot
    );
    tx.commit().unwrap();
    let (parent, trust): (Option<String>, String) = conn
        .query_row(
            "SELECT parent_id, script_trust FROM node WHERE id = ?1",
            [&by_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((parent, trust.as_str()), (None, "untrusted"));
    assert_eq!(names(&conn, &workspace, "order"), ["getOrderById"]);

    // Whole collection. An item inside cannot come back on its own.
    let tx = conn.transaction().unwrap();
    trash::delete_collection(&tx, &collection).unwrap();
    assert!(matches!(
        trash::restore_node(&tx, &orders),
        Err(StoreError::NotFound("collection"))
    ));
    tx.commit().unwrap();
    assert!(names(&conn, &workspace, "login").is_empty());
    let tx = conn.transaction().unwrap();
    trash::restore_collection(&tx, &collection).unwrap();
    tx.commit().unwrap();
    assert_eq!(names(&conn, &workspace, "login"), ["Login"]);

    // What was kept up step by step equals an index built from nothing.
    let words = ["order", "login", "example", "v1", "one", "x"];
    let kept: Vec<_> = words.iter().map(|w| names(&conn, &workspace, w)).collect();
    let tx = conn.transaction().unwrap();
    search::rebuild(&tx).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        kept,
        words
            .iter()
            .map(|w| names(&conn, &workspace, w))
            .collect::<Vec<_>>()
    );
    assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
}

#[test]
fn saving_checks_the_revision_and_updates_the_index() {
    let (_dir, mut conn, workspace) = database();
    import(&mut conn, &workspace, TREE, &vault());
    let id = node_id(&conn, "Login");
    let (doc, rev) = collection::load_doc(&conn, &id).unwrap();
    let mut tree = parse(&doc).unwrap();
    tree.as_object_mut()
        .unwrap()
        .set("name", Value::string("Sign in"));
    let tx = conn.transaction().unwrap();
    assert_eq!(
        collection::save_doc(&tx, &id, &to_string(&tree), rev).unwrap(),
        rev + 1
    );
    assert!(
        matches!(collection::save_doc(&tx, &id, &doc, rev), Err(StoreError::Conflict { current_rev }) if current_rev == rev + 1)
    );
    tx.commit().unwrap();
    assert!(
        names(&conn, &workspace, "login").contains(&"Sign in".to_owned()),
        "the address still says login"
    );
    assert_eq!(names(&conn, &workspace, "sign"), ["Sign in"]);
}

/// Found by the kill test: saving put items of a deleted folder back into the
/// index, and removing a collection left its words there.
#[test]
fn the_index_only_knows_visible_items() {
    let (_dir, mut conn, workspace) = database();
    let collection = import(&mut conn, &workspace, TREE, &vault());
    let (orders, by_id) = (node_id(&conn, "Orders"), node_id(&conn, "getOrderById"));
    let (doc, rev) = collection::load_doc(&conn, &by_id).unwrap();
    let indexed = |conn: &rusqlite::Connection| {
        conn.query_row("SELECT count(*) FROM node_search_docsize", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    let tx = conn.transaction().unwrap();
    trash::delete_node(&tx, &orders).unwrap();
    assert!(matches!(
        collection::save_doc(&tx, &by_id, &doc, rev),
        Err(StoreError::NotFound(_))
    ));
    tx.commit().unwrap();
    assert_eq!(indexed(&conn), 2);
    let tx = conn.transaction().unwrap();
    trash::purge_collection(&tx, &collection).unwrap();
    tx.commit().unwrap();
    assert_eq!(indexed(&conn), 0);
}

/// data-model.md section 3: `secure_delete` alone leaves words in the index.
#[test]
fn deleted_words_leave_the_file_after_optimize() {
    let (dir, mut conn, workspace) = database();
    import(
        &mut conn,
        &workspace,
        &v21(r#"[{"name":"Zanzibarproject","request":"u"},{"name":"other"}]"#),
        &vault(),
    );
    let on_disk = |conn: &rusqlite::Connection| {
        db::truncate_log(conn).unwrap();
        std::fs::read(dir.path().join(db::DB_FILE))
            .unwrap()
            .windows(9)
            .any(|w| w.eq_ignore_ascii_case(b"zanzibarp"))
    };
    let id = node_id(&conn, "Zanzibarproject");
    let tx = conn.transaction().unwrap();
    trash::delete_node(&tx, &id).unwrap();
    tx.execute("DELETE FROM node WHERE id = ?1", [&id]).unwrap();
    tx.commit().unwrap();
    println!("still in the file before optimize: {}", on_disk(&conn));
    search::forget_deleted_words(&conn).unwrap();
    assert!(!on_disk(&conn));
}

/// Permanent deletion of deep folders uses one trigger level per folder.
#[test]
fn deep_folders_can_be_deleted_for_good() {
    let (_dir, mut conn, workspace) = database();
    let id = import(
        &mut conn,
        &workspace,
        &v21(&format!(
            "{}[]{}",
            r#"[{"item":"#.repeat(490),
            "}]".repeat(490)
        )),
        &vault(),
    );
    conn.execute("DELETE FROM collection WHERE id = ?1", [&id])
        .unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM node", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn imported_collections_are_not_trusted() {
    let (_dir, mut conn, workspace) = database();
    let rows = collection::split(parse(&v21("[]")).unwrap(), &|v| vault().seal(v)).unwrap();
    let tx = conn.transaction().unwrap();
    collection::insert(&tx, &workspace, &rows, Trust::Untrusted).unwrap();
    let marks: (String, String) = tx
        .query_row("SELECT origin, script_trust FROM collection", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(marks, ("import".into(), "untrusted".into()));
}
