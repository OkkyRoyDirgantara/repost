#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! What a send takes from storage and gives back to it: its context, files, cookies and the
//! history with the bodies of responses.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use api_core::json;
use api_core::model::fill_text;
use api_core::settings::ProxyMode;
use api_store::{
    BodySource, CertificateFiles, CertificateInput, CookieEdit, CookieId, Draft, GrantPurpose,
    GrantScope, HeaderValue, HistoryEntry, HistoryOutcome, HistoryPage, ItemId, NewHistory,
    NewResponse, NewTab, Passphrase, Place, ResponseTimes, Running, ScriptChange, ScriptRow,
    ScriptTable, ScriptValue, SecretError, SecretText, SendContext, SendOrigin, StoreError,
    StoreEvent, StoreHandle, StoredBody, StoredCookie, TabKind, Trust, VariableOwner,
};
use common::app::{App, collection_file, collection_id, collection_text};
use common::{
    FakeKeychain, count, expect_event, files_with, first_workspace, folder, marker_in, open_tab,
    request_with, start, start_unlocked,
};

/// A path from the root, which has a drive on Windows.
fn rooted(path: &str) -> PathBuf {
    let drive = if cfg!(windows) { "C:" } else { "" };
    format!("{drive}{path}").into()
}

fn begin(dir: &Path) -> (Running, String) {
    let running = start_unlocked(dir, &Arc::default());
    let workspace = first_workspace(&running);
    (running, workspace)
}

fn origin(workspace: &str) -> SendOrigin {
    SendOrigin {
        workspace_id: workspace.into(),
        tab_id: "t1".into(),
        node_id: None,
        environment_id: None,
        trust: Trust::Trusted,
    }
}

fn sent(workspace: &str, at: i64, url: &str) -> NewHistory {
    NewHistory {
        origin: origin(workspace),
        at,
        method: "GET".into(),
        url_display: url.into(),
        outcome: HistoryOutcome::Completed,
        status: Some(200),
        duration_ms: Some(12),
        size_bytes: Some(5),
        doc: request_with("hunter2", url),
        response: Some(NewResponse {
            reason: "OK".into(),
            headers: vec![
                ("Content-Type".into(), "text/plain".into()),
                ("Set-Cookie".into(), "sid=tasty; Path=/".into()),
                ("Set-Cookie".into(), String::new()),
            ],
            times: ResponseTimes {
                dns: 1,
                connect: 2,
                proxy: 3,
                tls: 4,
                send: 5,
                wait: 6,
                download: u64::from(u32::MAX) * 7,
            },
            complete: false,
            content_type: Some("text/plain".into()),
        }),
        body: Some(BodySource::Memory(Box::new(b"hello".to_vec()))),
    }
}

fn add(store: &StoreHandle, new: NewHistory) -> String {
    let added = store.add_history(new).wait().unwrap();
    assert!(added.body_problem.is_none(), "{added:?}");
    added.id
}

fn keep_responses(store: &StoreHandle, max_entries: u64) {
    let change = move |all: &mut api_core::settings::Settings| {
        all.history.save_responses = true;
        all.history.max_entries = max_entries;
    };
    store.update_settings(change).wait().unwrap();
}

fn bodies(dir: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(dir.join("bodies")) {
        Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

fn body_of(entry: &HistoryEntry) -> &StoredBody {
    &entry.response.as_ref().unwrap().body
}

fn urls(page: &HistoryPage) -> Vec<&str> {
    page.rows.iter().map(|row| &*row.url_display).collect()
}

#[test]
fn an_entry_comes_back_as_it_was_sent() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    keep_responses(store, 100);
    let events = store.events();
    let id = add(store, sent(&workspace, 1_000, "https://a.example/x"));
    expect_event(
        &events,
        |event| matches!(event, StoreEvent::HistoryChanged { workspace_id } if *workspace_id == workspace),
    );
    let entry = store.history_entry(&*id).wait().unwrap();
    assert_eq!(entry.row.at, 1_000);
    assert_eq!(entry.row.method, "GET");
    assert_eq!(entry.row.outcome, HistoryOutcome::Completed);
    assert_eq!(
        (
            entry.row.status,
            entry.row.duration_ms,
            entry.row.size_bytes
        ),
        (Some(200), Some(12), Some(5))
    );
    assert_eq!(entry.trust, Trust::Trusted);
    let token = store.open_secret(marker_in(&entry.doc)).wait().unwrap();
    assert_eq!(token.as_str(), "hunter2");

    let sent = sent(&workspace, 1_000, "https://a.example/x").response;
    let sent = sent.unwrap();
    let response = entry.response.as_ref().unwrap();
    assert_eq!(response.reason, "OK");
    assert_eq!(response.times, sent.times);
    assert!(!response.complete);
    assert_eq!(response.headers.len(), 3);
    assert_eq!(
        response.headers[0],
        (
            "Content-Type".into(),
            HeaderValue::Text("text/plain".into())
        )
    );
    let HeaderValue::Secret(cookie) = &response.headers[1].1 else {
        panic!("the cookie is shown");
    };
    let cookie = store.open_secret(&**cookie).wait().unwrap();
    assert_eq!(cookie.as_str(), "sid=tasty; Path=/");
    let StoredBody::File {
        path,
        len,
        content_type,
    } = &response.body
    else {
        panic!("{:?}", response.body);
    };
    assert_eq!(std::fs::read(path).unwrap(), b"hello");
    assert_eq!((*len, content_type.as_deref()), (5, Some("text/plain")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
    }
    assert!(files_with(dir.path(), "tasty").is_empty());
}

#[test]
fn responses_are_only_kept_when_the_user_wants_it() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    let id = add(store, sent(&workspace, 1, "https://a.example"));
    let entry = store.history_entry(id).wait().unwrap();
    assert_eq!(entry.row.status, Some(200), "the line shows it anyway");
    assert_eq!(entry.response, None);
    assert_eq!(bodies(dir.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_body_file_is_copied_and_the_temporary_file_released() {
    struct Temporary(tempfile::NamedTempFile, std::sync::mpsc::Sender<()>);
    impl Drop for Temporary {
        fn drop(&mut self) {
            assert!(self.0.path().exists());
            self.1.send(()).unwrap();
        }
    }
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    keep_responses(store, 100);
    let file = tempfile::NamedTempFile::new().unwrap();
    // A download that was stopped: the file may be longer than what counts.
    std::fs::write(file.path(), b"hello and more").unwrap();
    let (released, was_released) = std::sync::mpsc::channel();
    let source = |len| BodySource::File {
        path: file.path().to_owned(),
        len,
        keep: Box::new(()),
    };
    let id = add(
        store,
        NewHistory {
            body: Some(source(5)),
            ..sent(&workspace, 1, "https://a.example")
        },
    );
    let entry = store.history_entry(id).wait().unwrap();
    let StoredBody::File { path, .. } = body_of(&entry) else {
        panic!();
    };
    assert_eq!(std::fs::read(path).unwrap(), b"hello");

    // Shorter than it should be: the entry stays, its body does not.
    let added = store
        .add_history(NewHistory {
            body: Some(source(500)),
            ..sent(&workspace, 2, "https://b.example")
        })
        .wait()
        .unwrap();
    assert!(matches!(added.body_problem, Some(StoreError::Io(_))));
    let entry = store.history_entry(added.id).wait().unwrap();
    assert_eq!(*body_of(&entry), StoredBody::None);
    assert_eq!(bodies(dir.path()).len(), 1);

    let path = file.path().to_owned();
    let keep = Temporary(file, released);
    let new = NewHistory {
        body: Some(BodySource::File {
            path,
            len: 5,
            keep: Box::new(keep),
        }),
        ..sent(&workspace, 3, "https://c.example")
    };
    add(store, new);
    was_released.recv().unwrap();
}

#[test]
fn the_history_comes_in_pages_and_can_be_filtered() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    // Three at the same moment: the page break may fall between them.
    for (at, name) in [
        (5, "five"),
        (3, "three-a"),
        (3, "three-b"),
        (3, "three-c"),
        (9, "nine"),
    ] {
        let mut new = sent(&workspace, at, &format!("https://API.example/{name}"));
        if name == "nine" {
            new.method = "DELETE".into();
        }
        add(store, new);
    }
    let list = |filter: &str, after, limit| {
        store
            .history(&*workspace, filter, after, limit)
            .wait()
            .unwrap()
    };
    let all = list("", None, 100);
    let expected = ["nine", "five", "three-c", "three-b", "three-a"];
    assert_eq!(
        urls(&all),
        expected.map(|name| format!("https://API.example/{name}"))
    );
    assert_eq!((all.next, all.damaged), (None, 0));
    let mut paged = Vec::new();
    let mut after = None;
    loop {
        let page = list("", after, 2);
        assert!(page.rows.len() <= 2);
        paged.extend(page.rows);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(paged, all.rows);

    assert_eq!(urls(&list("api THREE", None, 10)).len(), 3);
    assert_eq!(
        urls(&list("delete", None, 10)),
        ["https://API.example/nine"]
    );
    assert!(list("nothing", None, 10).rows.is_empty());
    // Signs of a search language are just text.
    assert!(list("%", None, 10).rows.is_empty());
    let first = list("three", None, 1);
    let second = list("three", first.next, 5);
    assert_eq!((first.rows.len(), second.rows.len()), (1, 2));
    assert!(
        store
            .history("other", "", None, 5)
            .wait()
            .unwrap()
            .rows
            .is_empty()
    );
}

#[test]
fn the_oldest_entries_go_with_their_bodies() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    keep_responses(store, 3);
    let ids: Vec<String> = [50, 10, 30, 40, 20]
        .iter()
        .map(|at| {
            add(
                store,
                NewHistory {
                    ..sent(&workspace, *at, &format!("https://{at}.example"))
                },
            )
        })
        .collect();
    let page = store.history(&*workspace, "", None, 10).wait().unwrap();
    let at: Vec<i64> = page.rows.iter().map(|row| row.at).collect();
    assert_eq!(at, [50, 40, 30]);
    assert_eq!(bodies(dir.path()).len(), 3);
    assert_eq!(count(store, "SELECT count(*) FROM response_body"), 3);

    store.delete_history(&*ids[0]).wait().unwrap();
    assert_eq!(bodies(dir.path()).len(), 2);
    assert!(matches!(
        store.delete_history(&*ids[0]).wait(),
        Err(StoreError::NotFound(_))
    ));
    assert_eq!(store.clear_history(&*workspace).wait().unwrap(), 2);
    assert!(bodies(dir.path()).is_empty());
    assert_eq!(count(store, "SELECT count(*) FROM response_body"), 0);
    assert!(files_with(dir.path(), "40.example").is_empty());

    // A smaller limit also counts for what is there already.
    for at in 0..3 {
        add(store, sent(&workspace, at, "https://a.example"));
    }
    keep_responses(store, 1);
    store.shutdown().unwrap();
    drop(running);
    let (running, _) = begin_again(dir.path());
    let store = &running.store;
    assert_eq!(count(store, "SELECT count(*) FROM history"), 1);
    assert_eq!(bodies(dir.path()).len(), 1);
}

#[test]
fn a_start_removes_bodies_that_belong_to_nothing_and_says_when_one_is_missing() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let store = &running.store;
    keep_responses(store, 100);
    let whole = add(store, sent(&workspace, 1, "https://whole.example"));
    let gone = add(store, sent(&workspace, 2, "https://gone.example"));
    let cut = add(store, sent(&workspace, 3, "https://cut.example"));
    let path = |id: &String| {
        let entry = store.history_entry(&**id).wait().unwrap();
        match body_of(&entry) {
            StoredBody::File { path, .. } => path.clone(),
            other => panic!("{other:?}"),
        }
    };
    let whole_path = path(&whole);
    std::fs::remove_file(path(&gone)).unwrap();
    std::fs::write(path(&cut), b"he").unwrap();
    let orphan = dir.path().join("bodies").join(api_store::new_id());
    std::fs::write(&orphan, b"left by a kill").unwrap();
    let foreign = dir.path().join("bodies").join("notes.txt");
    std::fs::write(&foreign, b"of the user").unwrap();
    // A row that points outside of the folder must not read or delete anything there.
    let outside = dir.path().join("outside");
    std::fs::write(&outside, b"hello").unwrap();
    store
        .wait(|s| {
            s.conn.execute_batch(
                "INSERT INTO response_body VALUES ('../outside', '../outside', NULL, 5, 1);",
            )?;
            Ok(())
        })
        .unwrap();
    store.shutdown().unwrap();
    drop(running);

    let running = start_unlocked(dir.path(), &keys);
    let store = &running.store;
    let state = |id: &String| {
        let entry = store.history_entry(&**id).wait().unwrap();
        body_of(&entry).clone()
    };
    assert!(matches!(state(&whole), StoredBody::File { .. }));
    assert_eq!(state(&gone), StoredBody::Missing);
    assert_eq!(state(&cut), StoredBody::Missing);
    assert!(whole_path.exists() && foreign.exists() && outside.exists());
    assert!(!orphan.exists());
    assert_eq!(count(store, "SELECT count(*) FROM response_body"), 3);
}

fn cookie(domain: &str, value: &str, expires_at: Option<i64>) -> StoredCookie {
    StoredCookie {
        id: CookieId {
            domain: domain.into(),
            path: "/".into(),
            name: "sid".into(),
        },
        value: SecretText::new(value),
        expires_at,
        attributes: r#"{"hostOnly":true,"createdAt":5}"#.into(),
    }
}

#[test]
fn cookies_survive_a_restart_and_expired_ones_do_not() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let store = &running.store;
    let far = api_store::now_ms() + 1_000_000;
    let all = [
        cookie("a.example", "one", None),
        cookie("b.example", "two", Some(far)),
        cookie("c.example", "old", Some(5)),
    ];
    let put = |cookie: &StoredCookie| CookieEdit::Put(cookie.clone());
    let edits = all.iter().map(put).collect();
    store
        .apply_cookie_changes(&*workspace, edits)
        .wait()
        .unwrap();
    assert_eq!(
        store.cookies(&*workspace).wait().unwrap().cookies,
        all,
        "expired ones are the business of the jar while the app runs"
    );
    let of_b = "SELECT rowid FROM secret WHERE id = (SELECT value_secret_id FROM cookie WHERE domain = 'b.example')";
    let row = count(store, of_b);
    // New attributes and the same value: no new row. A new value: the old one is gone at once.
    let mut same = cookie("b.example", "two", Some(far + 1));
    same.attributes = "{}".into();
    let edits = vec![
        CookieEdit::Put(same.clone()),
        CookieEdit::Put(cookie("a.example", "three", None)),
    ];
    store
        .apply_cookie_changes(&*workspace, edits)
        .wait()
        .unwrap();
    assert_eq!(count(store, of_b), row);
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 3);
    store.shutdown().unwrap();
    drop(running);

    let running = start_unlocked(dir.path(), &keys);
    let store = &running.store;
    let list = store.cookies(&*workspace).wait().unwrap();
    assert_eq!(list.cookies, [cookie("a.example", "three", None), same]);
    assert_eq!((list.closed.len(), list.damaged), (0, 0));
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 2);

    let events = store.events();
    let gone = CookieEdit::Remove(cookie("a.example", "", None).id);
    store
        .apply_cookie_changes(&*workspace, vec![gone.clone(), gone])
        .wait()
        .unwrap();
    expect_event(&events, |event| {
        matches!(event, StoreEvent::CookiesChanged { .. })
    });
    assert_eq!(store.clear_cookies(&*workspace).wait().unwrap(), 1);
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 0);
}

#[test]
fn the_changes_of_a_jar_are_written_together_or_not_at_all() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    let mut bad = cookie("b.example", "two", None);
    bad.attributes = "no json".into();
    let edits = vec![
        CookieEdit::Put(cookie("a.example", "one", None)),
        CookieEdit::Put(bad),
    ];
    assert!(
        store
            .apply_cookie_changes(&*workspace, edits)
            .wait()
            .is_err()
    );
    assert_eq!(
        store.cookies(&*workspace).wait().unwrap(),
        Default::default()
    );
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 0);
    let put = vec![CookieEdit::Put(cookie("a.example", "one", None))];
    let refused = store.apply_cookie_changes("no-workspace", put).wait();
    assert!(matches!(refused, Err(StoreError::NotFound("workspace"))));
}

#[test]
fn cookies_without_a_key_wait_in_memory() {
    let dir = folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    let store = &running.store;
    let put = |value| vec![CookieEdit::Put(cookie("a.example", value, None))];
    store
        .apply_cookie_changes(&*workspace, put("one"))
        .wait()
        .unwrap();
    store
        .apply_cookie_changes(&*workspace, put("two"))
        .wait()
        .unwrap();
    let list = store.cookies(&*workspace).wait().unwrap();
    assert_eq!(list.cookies, [cookie("a.example", "two", None)]);
    let gone = CookieEdit::Remove(list.cookies[0].id.clone());
    store
        .apply_cookie_changes(&*workspace, vec![gone])
        .wait()
        .unwrap();
    assert!(
        store
            .cookies(&*workspace)
            .wait()
            .unwrap()
            .cookies
            .is_empty()
    );
    assert!(!store.secrets_status().wait().unwrap().only_in_memory);
    store
        .apply_cookie_changes(&*workspace, put("three"))
        .wait()
        .unwrap();
    store
        .unlock_secrets(Arc::new(FakeKeychain::default()))
        .wait()
        .unwrap();
    let list = store.cookies(&*workspace).wait().unwrap();
    assert_eq!(list.cookies, [cookie("a.example", "three", None)]);
    assert_eq!(count(store, "SELECT count(*) FROM cookie"), 1);
}

#[test]
fn the_domains_for_scripts_are_a_plain_list() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    let add = |domain: &str| store.add_cookie_script_domain(&*workspace, domain).wait();
    assert_eq!(add(" Example.COM ").unwrap(), ["example.com"]);
    assert_eq!(add("example.com").unwrap(), ["example.com"]);
    assert_eq!(add("api.dev").unwrap(), ["api.dev", "example.com"]);
    for wrong in ["", "  ", "two words"] {
        assert!(matches!(add(wrong), Err(StoreError::Invalid(_))));
    }
    let left = store.remove_cookie_script_domain(&*workspace, "api.dev");
    assert_eq!(left.wait().unwrap(), ["example.com"]);
    let list = store.cookie_script_domains(&*workspace).wait().unwrap();
    assert_eq!(list, ["example.com"]);
}

#[test]
fn a_file_stays_allowed_when_the_request_is_saved() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    open_tab(store, "t1", &workspace);
    open_tab(store, "t2", &workspace);
    let tab = || GrantScope::Tab("t1".into());
    let granted = |scope: GrantScope, purpose| -> Vec<PathBuf> {
        let list = store.file_grants(scope, purpose).wait().unwrap();
        list.into_iter().map(|grant| grant.real_path).collect()
    };
    let attachment = GrantPurpose::Attachment;
    for _ in 0..2 {
        store
            .add_file_grant(tab(), attachment, rooted("/files/a.png"))
            .wait()
            .unwrap();
    }
    let relative = store.add_file_grant(tab(), attachment, "a.png").wait();
    assert!(matches!(relative, Err(StoreError::Invalid(_))));
    store
        .add_file_grant(
            GrantScope::Settings,
            GrantPurpose::Certificate,
            rooted("/files/cert.pem"),
        )
        .wait()
        .unwrap();
    assert_eq!(granted(tab(), attachment), [rooted("/files/a.png")]);
    assert!(granted(tab(), GrantPurpose::Certificate).is_empty());
    assert!(granted(GrantScope::Tab("t2".into()), attachment).is_empty());

    let collection = store.create_collection(&*workspace, "C").wait().unwrap().id;
    let saved = store
        .save_new_request(
            Place::in_collection(&*collection),
            r#"{"request":{}}"#,
            Some("t1".into()),
        )
        .wait()
        .unwrap();
    let of_collection = || GrantScope::Collection(collection.clone());
    assert_eq!(
        granted(of_collection(), attachment),
        [rooted("/files/a.png")]
    );
    // A file picked in the tab now belongs to the collection at once.
    store
        .add_file_grant(tab(), attachment, rooted("/files/b.png"))
        .wait()
        .unwrap();
    assert_eq!(granted(of_collection(), attachment).len(), 2);
    let context = store.send_context("t1", "{}").wait().unwrap();
    assert_eq!(context.files.granted.len(), 2);
    assert_eq!(context.files.data_folder, dir.path());
    assert_eq!(context.files.working_folder, dir.path().join("files"));

    let removed = store.remove_file_grant(of_collection(), attachment, rooted("/files/a.png"));
    assert!(removed.wait().unwrap());
    assert_eq!(granted(tab(), attachment), [rooted("/files/b.png")]);
    let again = store.remove_file_grant(tab(), attachment, rooted("/files/a.png"));
    assert!(!again.wait().unwrap());

    // The request is deleted: its tab counts as one that was never saved.
    store.delete(ItemId::Node(saved.row.id)).wait().unwrap();
    store
        .add_file_grant(tab(), attachment, rooted("/files/c.png"))
        .wait()
        .unwrap();
    assert_eq!(granted(of_collection(), attachment).len(), 1);
    assert_eq!(granted(tab(), attachment).len(), 2);

    // Nothing is left of a tab that is gone.
    store
        .wait(|s| {
            s.conn.execute("DELETE FROM tab WHERE id = 't1'", [])?;
            Ok(())
        })
        .unwrap();
    store.shutdown().unwrap();
    drop(running);
    let (running, _) = begin_again(dir.path());
    assert_eq!(
        count(&running.store, "SELECT count(*) FROM file_grant"),
        2,
        "the collection and the settings keep theirs"
    );
}

/// The key of the last start is not needed here.
fn begin_again(dir: &Path) -> (Running, String) {
    let running = start(dir);
    let workspace = first_workspace(&running);
    (running, workspace)
}

const SCRIPT: &str = r#""event":[{"listen":"test","script":{"exec":["1"]}}]"#;

#[test]
fn a_send_gets_the_parents_and_only_the_secrets_it_uses() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    let collection = store.create_collection(&*workspace, "Shop").wait().unwrap();
    let doc = format!(
        r#"{{"info":{{"name":"Shop"}},"auth":{{"type":"bearer","bearer":[{{"key":"token","value":"of-the-collection"}}],"basic":[{{"key":"password","value":"not-used"}}]}},"item":[],{SCRIPT}}}"#
    );
    store
        .save_collection(&*collection.id, doc, 1, None)
        .wait()
        .unwrap();
    let mut place = Place::in_collection(&*collection.id);
    for name in ["Outer", "Inner"] {
        let folder = store.create_folder(place, name).wait().unwrap();
        place = Place::in_folder(folder.id);
    }
    let Place { parent, .. } = &place;
    let api_store::Parent::Folder(inner) = parent.clone() else {
        panic!();
    };
    let doc = r#"{"name":"Inner","protocolProfileBehavior":{"strictSSL":false},"description":"long","item":[]}"#;
    store.save_node(&*inner, doc, 1, None).wait().unwrap();
    open_tab(store, "t1", &workspace);
    let saved = store
        .save_new_request(
            place,
            r#"{"name":"R","request":{"url":"https://x"}}"#,
            Some("t1".into()),
        )
        .wait()
        .unwrap();

    let unsaved = r#"{"name":"R","request":{"url":"https://changed"}}"#;
    let context = store.send_context("t1", unsaved).wait().unwrap();
    assert_eq!(api_core::json::to_string(&context.item), unsaved);
    let names: Vec<&str> = context.parents.iter().map(|p| &*p.name).collect();
    assert_eq!(names, ["Shop", "Outer", "Inner"]);
    assert!(matches!(context.parents[0].item, ItemId::Collection(_)));
    let members = |index: usize| {
        let doc = context.parents[index].doc.as_object().unwrap();
        doc.iter()
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(members(0), ["auth", "event"]);
    assert_eq!(
        members(1),
        ["event"],
        "an empty list, as in every new folder"
    );
    assert_eq!(members(2), ["protocolProfileBehavior"]);
    assert_eq!(context.secrets.len(), 1);
    let id = marker_in(&api_core::json::to_string(&context.parents[0].doc));
    assert_eq!(context.secrets.get(&id), Some("of-the-collection"));
    assert_eq!(
        context.origin.node_id.as_deref(),
        Some(saved.row.id.as_str())
    );
    assert_eq!(context.origin.workspace_id, workspace);
    assert_eq!(context.origin.trust, Trust::Trusted);
    assert_eq!(context.scopes.collection.len(), 0);

    // An authorization of its own, also "none", and nothing above it counts.
    for own in [
        r#"{"request":{"auth":{"type":"noauth"}}}"#,
        r#"{"request":{"auth":{"type":"basic","basic":[{"key":"username","value":"ann"}]}}}"#,
    ] {
        let context = store.send_context("t1", own).wait().unwrap();
        assert!(context.secrets.is_empty());
    }
    // A marker at a place where it means nothing is not opened: an imported file could name
    // any id there.
    let sneaky = format!(
        r#"{{"request":{{"auth":{{"type":"bearer","bearer":[{{"key":"other","value":{{"$secret":"{id}"}}}}]}}}}}}"#
    );
    let context = store.send_context("t1", sneaky).wait().unwrap();
    assert!(context.secrets.is_empty());

    // A deleted request has no parents any more.
    store.delete(ItemId::Node(saved.row.id)).wait().unwrap();
    let context = store.send_context("t1", unsaved).wait().unwrap();
    assert!(context.parents.is_empty() && context.secrets.is_empty());

    for wrong in ["[]", "{"] {
        assert!(store.send_context("t1", wrong).wait().is_err());
    }
    assert!(matches!(
        store.send_context("no-tab", "{}").wait(),
        Err(StoreError::NotFound("tab"))
    ));
}

#[test]
fn the_password_of_the_proxy_is_a_secret_like_the_others() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let store = &running.store;
    open_tab(store, "t1", &workspace);
    let change = |all: &mut api_core::settings::Settings| {
        all.network.proxy.mode = ProxyMode::Manual;
        all.network.proxy.url = "http://proxy:8080".into();
        all.network.proxy.username = "ann".into();
    };
    store.update_settings(change).wait().unwrap();
    let events = store.events();
    let set = |text: &str| {
        store
            .set_proxy_password(Some(SecretText::new(text)))
            .wait()
            .unwrap()
    };
    let first = set("hunter2").network.proxy.password.unwrap();
    expect_event(&events, |event| {
        matches!(event, StoreEvent::SettingsChanged { .. })
    });
    assert_eq!(set("hunter2").network.proxy.password.as_ref(), Some(&first));
    assert_eq!(count(store, "SELECT count(*) FROM secret"), 1);
    let context = store.send_context("t1", "{}").wait().unwrap();
    assert_eq!(context.secrets.get(&first.0), Some("hunter2"));
    assert!(files_with(dir.path(), "hunter2").is_empty());
    store.shutdown().unwrap();
    drop(running);

    // Locked: whether the request goes through the proxy is for the engine to say.
    let running = start(dir.path());
    let store = &running.store;
    let context = store.send_context("t1", "{}").wait().unwrap();
    assert!(context.secrets.is_empty());
    assert_eq!(context.network_problem, Some(SecretError::Waiting));
    let settings = store.set_proxy_password(None).wait().unwrap();
    assert_eq!(settings.network.proxy.password, None);
}

fn pem(host: &str, port: Option<u16>, passphrase: Passphrase) -> CertificateInput {
    CertificateInput {
        host: host.into(),
        port,
        files: CertificateFiles::Pem {
            certificate: rooted("/keys/a.pem"),
            key: rooted("/keys/a.key"),
        },
        passphrase,
        enabled: true,
    }
}

#[test]
fn certificates_come_along_with_their_passphrases() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    let running = start_unlocked(dir.path(), &keys);
    let workspace = first_workspace(&running);
    let store = &running.store;
    open_tab(store, "t1", &workspace);
    let set = |text: &str| Passphrase::Set(SecretText::new(text));

    let input = pem("  *.b.test ", None, set("pass-phrase-7"));
    let all = store.save_certificate(None, input).wait().unwrap();
    assert_eq!((all[0].host.as_str(), all[0].port), ("*.b.test", None));
    let (b, first) = (all[0].id.clone(), all[0].passphrase.clone().unwrap());
    let input = CertificateInput {
        files: CertificateFiles::Pfx(rooted("/keys/a.pfx")),
        ..pem("A.test", Some(8443), Passphrase::Keep)
    };
    let all = store.save_certificate(None, input).wait().unwrap();
    let hosts: Vec<_> = all.iter().map(|c| c.host.as_str()).collect();
    assert_eq!(hosts, ["*.b.test", "A.test"]);
    let a = all.iter().find(|c| c.host == "A.test").unwrap().clone();
    assert_eq!(a.files, CertificateFiles::Pfx(rooted("/keys/a.pfx")));
    assert_eq!(a.passphrase, None);

    let context = store.send_context("t1", "{}").wait().unwrap();
    assert_eq!(context.certificates.len(), 2);
    assert_eq!(context.secrets.get(&first), Some("pass-phrase-7"));
    assert!(files_with(dir.path(), "pass-phrase-7").is_empty());

    // The passphrase stays when only the host changes, and goes with an empty text.
    let input = pem("c.test", None, Passphrase::Keep);
    let all = store
        .save_certificate(Some(b.clone()), input)
        .wait()
        .unwrap();
    let changed = all.iter().find(|c| c.id == b).unwrap();
    assert_eq!(changed.passphrase.as_ref(), Some(&first));
    let input = pem("c.test", None, set(""));
    let all = store
        .save_certificate(Some(b.clone()), input)
        .wait()
        .unwrap();
    assert!(all.iter().all(|c| c.passphrase.is_none()));

    store.enable_certificate(&*b, false).wait().unwrap();
    let context = store.send_context("t1", "{}").wait().unwrap();
    assert_eq!(context.certificates, std::slice::from_ref(&a));
    assert_eq!(store.remove_certificate(&*b).wait().unwrap(), [a]);

    for host in ["", " ", "https://a.test", "a.test/x", "a b"] {
        let input = pem(host, None, Passphrase::Keep);
        let refused = store.save_certificate(None, input).wait();
        assert!(matches!(refused, Err(StoreError::Invalid(_))), "{host}");
    }
    let relative = CertificateInput {
        files: CertificateFiles::Pfx("a.pfx".into()),
        ..pem("a.test", None, Passphrase::Keep)
    };
    assert!(store.save_certificate(None, relative).wait().is_err());
    let gone = pem("a.test", None, Passphrase::Keep);
    let missing = store.save_certificate(Some(b.clone()), gone).wait();
    assert!(matches!(missing, Err(StoreError::NotFound(_))));
    assert!(store.enable_certificate(b, true).wait().is_err());
    assert_eq!(store.certificates().wait().unwrap().len(), 1);
}

#[test]
fn a_passphrase_that_is_locked_is_for_the_engine_to_report() {
    let dir = folder();
    let keys = Arc::new(FakeKeychain::default());
    {
        let running = start_unlocked(dir.path(), &keys);
        let workspace = first_workspace(&running);
        open_tab(&running.store, "t1", &workspace);
        let secret = Passphrase::Set(SecretText::new("pass"));
        let input = pem("a.test", None, secret);
        running.store.save_certificate(None, input).wait().unwrap();
        running.store.shutdown().unwrap();
    }
    let running = start(dir.path());
    let context = running.store.send_context("t1", "{}").wait().unwrap();
    assert!(context.secrets.is_empty());
    assert_eq!(context.certificates.len(), 1);
    assert_eq!(context.network_problem, Some(SecretError::Waiting));
}

/// A new token is asked for with the authorization of the tab: a request, a folder or a
/// collection.
#[test]
fn the_context_of_a_token_fits_the_kind_of_the_tab() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    let collection = store
        .create_collection(&*workspace, "Shop")
        .wait()
        .unwrap()
        .id;
    let place = Place::in_collection(&*collection);
    let folder = store.create_folder(place, "Orders").wait().unwrap().id;
    let place = Place::in_folder(&*folder);
    let doc = r#"{"name":"R","request":{"url":"https://a.test"}}"#;
    let saved = store.save_new_request(place, doc, None).wait().unwrap();

    let auth = r#""auth":{"type":"oauth2","oauth2":[{"key":"accessTokenUrl","value":"u"}]}"#;
    let own = format!(
        r#"{{"info":{{"name":"X"}},{auth},"item":[],"protocolProfileBehavior":{{"strictSSL":false}}}}"#
    );
    for (tab, kind, target, parents) in [
        ("c", TabKind::Collection, &collection, 0),
        ("f", TabKind::Folder, &folder, 1),
        ("r", TabKind::Request, &saved.row.id, 2),
    ] {
        let open = NewTab {
            id: tab.to_owned(),
            target_id: Some(target.clone()),
            ..NewTab::new(&*workspace, kind)
        };
        store.open_tab(open).wait().unwrap();
        let doc = match kind {
            TabKind::Request => format!(r#"{{"request":{{{auth}}}}}"#),
            _ => own.clone(),
        };
        let context = store.token_context(tab, &*doc).wait().unwrap();
        let kind = context.item.get("request").and_then(|r| r.get("auth"));
        let kind = kind
            .and_then(|auth| auth.get("type"))
            .and_then(|t| t.as_str());
        assert_eq!(kind, Some("oauth2"), "{tab}");
        assert_eq!(context.parents.len(), parents, "{tab}");
        assert!(context.item.get("info").is_none());
        // Nothing else of a folder or a collection can be sent.
        let sent = store.send_context(tab, &*doc).wait();
        assert_eq!(sent.is_ok(), tab == "r", "{tab}");
    }
}

/// A request in a collection whose scripts are not trusted, or are.
fn with_script(store: &StoreHandle, workspace: &str, trusted: bool) -> (String, String) {
    let collection = store.create_collection(workspace, "C").wait().unwrap().id;
    let doc = format!(r#"{{"name":"R","request":{{}},{SCRIPT}}}"#);
    let node = store
        .save_new_request(Place::in_collection(&*collection), doc, None)
        .wait()
        .unwrap()
        .row
        .id;
    set_trust(store, &collection, trusted);
    (collection, node)
}

fn set_trust(store: &StoreHandle, collection: &str, trusted: bool) {
    let id = collection.to_owned();
    let word = if trusted { "trusted" } else { "untrusted" };
    store
        .wait(move |s| {
            s.conn.execute(
                "UPDATE collection SET script_trust = ?2 WHERE id = ?1",
                [&*id, word],
            )?;
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_send_uses_the_trust_of_today() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    let (collection, node) = with_script(store, &workspace, false);
    let tab = NewTab {
        id: "t1".into(),
        ..NewTab::new(&*workspace, TabKind::Request).showing(&*node, 1)
    };
    store.open_tab(tab).wait().unwrap();
    let doc = format!(r#"{{"request":{{}},{SCRIPT}}}"#);
    let trust = |doc: &str| {
        let context = store.send_context("t1", doc).wait().unwrap();
        context.origin.trust
    };
    assert_eq!(trust(&doc), Trust::Untrusted);
    let draft = |trust| Draft {
        tab_id: "t1".into(),
        doc: doc.clone(),
        trust,
    };
    store
        .put_draft(draft(Trust::Untrusted), Instant::now())
        .unwrap();
    set_trust(store, &collection, true);
    assert_eq!(trust(&doc), Trust::Trusted, "Trust was pressed since");
    // Gone from the collection: only what the draft says is left.
    store.delete(ItemId::Node(node)).wait().unwrap();
    assert_eq!(trust(&doc), Trust::Untrusted);
    store
        .put_draft(draft(Trust::Trusted), Instant::now())
        .unwrap();
    assert_eq!(trust(&doc), Trust::Trusted);
    set_trust(store, &collection, false);
    assert_eq!(trust(&doc), Trust::Untrusted);

    open_tab(store, "t2", &workspace);
    let context = store.send_context("t2", &*doc).wait().unwrap();
    assert_eq!(context.origin.trust, Trust::Trusted, "typed by the user");
}

#[test]
fn old_scripts_do_not_come_back_to_life_from_the_history() {
    let dir = folder();
    let (running, workspace) = begin(dir.path());
    let store = &running.store;
    let (collection, node) = with_script(store, &workspace, false);
    let old = format!(r#"{{"name":"R","request":{{}},{SCRIPT}}}"#);
    let entry = add(
        store,
        NewHistory {
            origin: SendOrigin {
                node_id: Some(node.clone()),
                trust: Trust::Untrusted,
                ..origin(&workspace)
            },
            doc: old.clone(),
            ..sent(&workspace, 1, "https://x")
        },
    );
    let show = |tab: &str| {
        let tab = NewTab {
            id: tab.into(),
            target_id: Some(entry.clone()),
            ..NewTab::new(&*workspace, TabKind::History)
        };
        store.open_tab(tab).wait().unwrap();
    };
    show("h1");
    set_trust(store, &collection, true);
    let trust = |doc: &str| {
        let context = store.send_context("h1", doc).wait().unwrap();
        assert_eq!(context.origin.node_id.as_deref(), Some(&*node));
        context.origin.trust
    };
    assert_eq!(trust(&old), Trust::Trusted, "the very scripts of today");
    // The bad script was removed, and what is left was trusted.
    let clean = r#"{"name":"R","request":{}}"#;
    let rev = store.save_node(&*node, clean, 1, None).wait().unwrap();
    assert_eq!(trust(&old), Trust::Untrusted);
    assert_eq!(trust(clean), Trust::Trusted);

    // Saving it over the request or as a new one does not make it trusted either.
    let untrusted = |id: &str| {
        let tree = store.collection_tree(&*collection).wait().unwrap();
        tree.iter().find(|row| row.id == id).unwrap().untrusted
    };
    let rev = store
        .save_node(&*node, clean, rev, Some("h1".into()))
        .wait()
        .unwrap();
    assert!(!untrusted(&node));
    let tab = store.tabs(&*workspace).wait().unwrap();
    assert_eq!(
        tab[0].kind,
        TabKind::Request,
        "it is a normal tab from then on"
    );
    assert_eq!(
        tab[0].target.as_ref().unwrap().name.as_deref(),
        Some("R"),
        "and shows the request"
    );
    show("h2");
    let place = Place::in_collection(&*collection);
    let new = store
        .save_new_request(place, &*old, Some("h2".into()))
        .wait()
        .unwrap();
    assert!(new.row.untrusted && untrusted(&new.row.id));
    show("h3");
    store
        .save_node(&*node, old, rev, Some("h3".into()))
        .wait()
        .unwrap();
    assert!(untrusted(&node));
}

/// The rows of a table of the scripts as `key=json`, with `*` after a secret, `-` before a row
/// that is off and `?` for one that is locked.
fn script_rows(table: &ScriptTable) -> Vec<String> {
    let line = |row: &ScriptRow| {
        let off = if row.enabled { "" } else { "-" };
        let star = if row.secret { "*" } else { "" };
        let value = if row.locked { "?" } else { &*row.value };
        format!("{off}{}{star}={value}", row.key)
    };
    table.rows.iter().map(line).collect()
}

/// Both forms of the variables hold the same rows.
fn assert_same_variables(context: &SendContext) {
    let tables = &context.script_tables;
    let none = Vec::new();
    let rows =
        |table: &Option<ScriptTable>| table.as_ref().map_or(none.clone(), |t| t.rows.clone());
    for (variables, rows) in [
        (&context.scopes.environment, rows(&tables.environment)),
        (&context.scopes.collection, rows(&tables.collection)),
        (&context.scopes.globals, tables.globals.rows.clone()),
    ] {
        assert_eq!(variables.len(), rows.len());
        for (variable, row) in variables.iter().zip(&rows) {
            let text = fill_text(&json::parse(&row.value).unwrap());
            let of_row = (&row.key, &text, row.enabled, row.secret, row.locked);
            let of_variable = (
                &variable.key,
                &variable.value,
                variable.enabled,
                variable.secret,
                variable.locked,
            );
            assert_eq!(of_row, of_variable);
        }
    }
}

#[test]
fn scripts_get_the_variables_of_the_send_with_their_types() {
    let app = App::new();
    let store = app.store();
    let text = collection_text(
        "Shop",
        r#"{"name":"R","request":{"url":"https://x"}}"#,
        r#","variable":[{"key":"number","value":12.50},{"key":"object","value":{"b":[1,null],"a":"x"}},
            {"key":"text","value":"say \"hi\" {{x}}"},{"key":"off","value":true,"disabled":true},
            {"key":"secret","value":7,"type":"secret"},{"value":"no key"},{"key":"no value"},{"key":"unset","value":1}]"#,
    );
    let mode = api_store::ImportMode::Add;
    let imported = store.import_collection(&*app.workspace, collection_file(&text), mode);
    let collection = VariableOwner::Collection(collection_id(imported.wait().unwrap().item));
    let set = |key: &str, value: &str| ScriptChange {
        owner: collection.clone(),
        key: key.into(),
        to: ScriptValue::Set {
            value: value.into(),
            secret: None,
        },
    };
    let unset = ScriptChange {
        to: ScriptValue::Unset,
        ..set("unset", "")
    };
    let changes = vec![unset, set("made", r#"{"by":"script"}"#), set("text", "[1]")];
    store.apply_script_changes(changes).wait().unwrap();
    store
        .add_cookie_script_domain(&*app.workspace, "example.com")
        .wait()
        .unwrap();
    app.add(&app.globals(), "g", "global", false);
    let node = store.wait(|s| Ok(common::node_id(&s.conn, "R"))).unwrap();
    let tab = NewTab {
        id: "stored".into(),
        target_id: Some(node),
        ..NewTab::new(&*app.workspace, TabKind::Request)
    };
    store.open_tab(tab).wait().unwrap();
    let context = store.send_context("stored", "{}").wait().unwrap();
    assert_same_variables(&context);
    let tables = &context.script_tables;
    assert_eq!(tables.environment, None, "none is active");
    let of_collection = tables.collection.as_ref().unwrap();
    assert_eq!(
        (&of_collection.owner, &*of_collection.name),
        (&collection, "Shop")
    );
    assert_eq!(
        script_rows(of_collection),
        [
            "number=12.50",
            r#"object={"b":[1,null],"a":"x"}"#,
            "text=[1]",
            "-off=true",
            "secret*=7",
            r#"made={"by":"script"}"#,
        ]
    );
    assert_eq!(
        (&tables.globals.owner, &*tables.globals.name),
        (&app.globals(), "")
    );
    assert_eq!(script_rows(&tables.globals), [r#"g="global""#]);
    assert_eq!(context.script_domains, ["example.com"]);

    let environment = app.environment("Dev");
    let owner = VariableOwner::Environment(environment.clone());
    app.add(&owner, "password", "say \"sekret\"", true);
    store
        .set_active_environment(&*app.workspace, Some(environment))
        .wait()
        .unwrap();
    // A request that was never saved belongs to no collection.
    open_tab(store, "draft", &app.workspace);
    let context = store.send_context("draft", "{}").wait().unwrap();
    assert_same_variables(&context);
    let tables = &context.script_tables;
    assert_eq!(tables.collection, None);
    let of_environment = tables.environment.as_ref().unwrap();
    assert_eq!(
        (&of_environment.owner, &*of_environment.name),
        (&owner, "Dev")
    );
    assert_eq!(
        script_rows(of_environment),
        [r#"password*="say \"sekret\"""#]
    );
    let shown = format!("{context:?} {tables:?}");
    assert!(
        !shown.contains("sekret") && !shown.contains("global\""),
        "{shown}"
    );
}

#[test]
fn scripts_see_that_a_secret_is_locked() {
    let mut app = App::new();
    let globals = app.globals();
    app.add(&globals, "password", "sekret", true);
    app.add(&globals, "plain", "1", false);
    open_tab(app.store(), "t1", &app.workspace);
    app.quit();
    let running = start(app.dir.path());
    let context = running.store.send_context("t1", "{}").wait().unwrap();
    assert_same_variables(&context);
    let table = &context.script_tables.globals;
    assert_eq!(script_rows(table), ["password*=?", r#"plain="1""#]);
    assert_eq!(table.rows[0].value, r#""""#);
}
