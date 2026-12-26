#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The OAuth 2.0 tokens that are kept: how a send gets them, and what they never do.

mod common;

use std::path::Path;
use std::sync::Arc;

use api_core::json::{self, Value};
use api_core::model::parts::TOKEN_LINK;
use api_store::{
    ExportSource, NewTab, Place, Running, SecretText, SendContext, StoreEvent, StoreHandle,
    TabKind, TokenInput, TokenValues,
};
use common::app::{App, collection_file, collection_id, collection_text};
use common::{
    FakeKeychain, count, expect_event, files_with, first_workspace, folder, open_tab,
    start_unlocked,
};

fn begin(dir: &Path, keys: &Arc<FakeKeychain>) -> (Running, String) {
    let running = start_unlocked(dir, keys);
    let workspace = first_workspace(&running);
    (running, workspace)
}

fn values(number: u32, expires_at: Option<i64>) -> TokenValues {
    TokenValues {
        access: SecretText::new(format!("access-{number}")),
        refresh: Some(SecretText::new(format!("refresh-{number}"))),
        id_token: None,
        token_type: "Bearer".into(),
        scope: Some("read".into()),
        expires_at,
        obtained_at: i64::from(number),
    }
}

fn input(name: &str, number: u32, replaces: Option<&str>) -> TokenInput {
    TokenInput {
        name: name.into(),
        values: values(number, Some(1_000)),
        renewal: Some(SecretText::new(r#"{"url":"http://a/token"}"#)),
        replaces: replaces.map(str::to_owned),
    }
}

fn block(id: &str) -> String {
    format!(
        r#"{{"type":"oauth2","oauth2":[{{"key":"accessToken","value":"old","type":"string"}},{{"key":"{TOKEN_LINK}","value":"{id}","type":"string"}}]}}"#
    )
}

fn request(auth: &str) -> String {
    format!(r#"{{"name":"A","request":{{"method":"GET","url":"http://a","auth":{auth}}}}}"#)
}

/// The token in the authorization of the item, as the engine would read it.
fn token_in(context: &SendContext, auth: &Value) -> Option<String> {
    let rows = auth.get("oauth2")?.as_array()?;
    let row = rows
        .iter()
        .find(|row| row.get("key").and_then(Value::as_str) == Some("accessToken"))?;
    let id = row.get("value")?.get("$secret")?.as_str()?;
    context.secrets.get(id).map(str::to_owned)
}

fn sent(store: &StoreHandle, doc: String) -> (SendContext, Option<String>) {
    let context = store.send_context("t1", doc).wait().unwrap();
    let auth = context.item.get("request").and_then(|r| r.get("auth"));
    let token = token_in(&context, auth.unwrap());
    (context, token)
}

#[test]
fn a_request_is_sent_with_the_token_as_it_is_now() {
    let (dir, keys) = (folder(), Arc::default());
    let (running, workspace) = begin(dir.path(), &keys);
    let store = &running.store;
    let events = store.events();
    open_tab(store, "t1", &workspace);
    let id = store.save_token(&*workspace, input(" CRM ", 1, None));
    let id = id.wait().unwrap();
    expect_event(&events, |e| matches!(e, StoreEvent::TokensChanged { .. }));
    let doc = request(&block(&id));

    let (context, token) = sent(store, doc.clone());
    assert_eq!(token.as_deref(), Some("access-1"));
    assert!(!json::to_string(&context.item).contains(TOKEN_LINK));
    let renewable = context.token.unwrap();
    assert_eq!(
        (&*renewable.id, &*renewable.name, renewable.expires_at),
        (&*id, "CRM", 1_000)
    );
    assert_eq!(renewable.refresh.as_str(), "refresh-1");
    assert_eq!(renewable.renewal.as_str(), r#"{"url":"http://a/token"}"#);

    // The server gives no new refresh token and no scope: the old ones stay.
    let renewed = TokenValues {
        refresh: None,
        scope: None,
        token_type: String::new(),
        ..values(2, Some(2_000))
    };
    store.renew_token(&*id, renewed).wait().unwrap();
    let (context, token) = sent(store, doc.clone());
    assert_eq!(token.as_deref(), Some("access-2"));
    let renewable = context.token.unwrap();
    assert_eq!(renewable.refresh.as_str(), "refresh-1");
    assert_eq!((renewable.expires_at, renewable.obtained_at), (2_000, 2));
    let list = store.tokens(&*workspace).wait().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].scope.as_deref(), Some("read"));
    assert_eq!(list[0].token_type, "Bearer");
    assert!(list[0].renews);

    // One that was asked for earlier comes late.
    store
        .renew_token(&*id, values(1, Some(9_000)))
        .wait()
        .unwrap();
    assert_eq!(sent(store, doc.clone()).1.as_deref(), Some("access-2"));
    assert_eq!(store.token_text(&*id).wait().unwrap().as_str(), "access-2");

    // Without an end there is nothing to renew.
    store.renew_token(&*id, values(3, None)).wait().unwrap();
    let (context, token) = sent(store, doc.clone());
    assert_eq!(token.as_deref(), Some("access-3"));
    assert!(context.token.is_none());

    store.remove_token(&*id).wait().unwrap();
    store.renew_token(&*id, values(4, None)).wait().unwrap();
    assert!(store.tokens(&*workspace).wait().unwrap().is_empty());
    // Not the text that stood there before the token.
    assert_eq!(sent(store, doc).1, None);
    assert!(files_with(dir.path(), "access-").is_empty());
    assert!(files_with(dir.path(), "refresh-").is_empty());
}

#[test]
fn a_new_token_takes_the_place_of_the_one_with_its_name() {
    let (dir, keys) = (folder(), Arc::default());
    let (running, workspace) = begin(dir.path(), &keys);
    let store = &running.store;
    let save = |input| store.save_token(&*workspace, input).wait().unwrap();
    let one = save(input("CRM", 1, None));
    // Another request may have a token with the same name and other rights.
    let two = save(input("CRM", 2, None));
    assert_ne!(one, two);
    assert_eq!(save(input("CRM", 3, Some(&one))), one);
    let other = save(input("Shop", 4, Some(&one)));
    assert_ne!(other, one);
    let unnamed = save(input("  ", 5, Some("gone")));
    let list = store.tokens(&*workspace).wait().unwrap();
    let shown: Vec<_> = list.iter().map(|t| (&*t.name, &*t.id)).collect();
    assert_eq!(
        shown,
        [
            ("CRM", &*one),
            ("CRM", &*two),
            ("Shop", &*other),
            ("Token", &*unnamed)
        ]
    );
    assert_eq!(store.token_text(&*one).wait().unwrap().as_str(), "access-3");
    let other = store.tokens("another workspace").wait().unwrap();
    assert!(other.is_empty());
    drop(running);

    // What the first token of "CRM" was is of no use to anybody.
    let (running, _) = begin(dir.path(), &keys);
    assert_eq!(count(&running.store, "SELECT count(*) FROM secret"), 4 * 3);
}

#[test]
fn the_token_of_a_parent_is_used_and_no_file_names_one() {
    let app = App::new();
    let store = app.store();
    let id = store.save_token(&*app.workspace, input("CRM", 1, None));
    let id = id.wait().unwrap();
    let auth = block(&id);
    let example = format!(
        r#"{{"name":"E","originalRequest":{{"method":"GET","url":"http://a","auth":{auth}}}}}"#
    );
    let own = format!(
        r#"{{"name":"F","auth":{auth},"item":[{{"name":"R","request":{{"method":"GET","url":"http://a","auth":{auth}}},"response":[{example}]}}]}}"#
    );
    let text = collection_text("C", &own, &format!(r#","auth":{auth}"#));

    // A file can't point at a token of the user, not even with the right id.
    let imported = store.import_collection(
        &*app.workspace,
        collection_file(&text),
        api_store::ImportMode::Add,
    );
    let collection = collection_id(imported.wait().unwrap().item);
    let links = "SELECT (SELECT count(*) FROM collection WHERE doc LIKE '%$token%')
                 + (SELECT count(*) FROM node WHERE doc LIKE '%$token%')
                 + (SELECT count(*) FROM example WHERE doc LIKE '%$token%')";
    assert_eq!(count(store, links), 0);

    // The user chooses the token for the collection.
    let doc = store.load_collection(&*collection).wait().unwrap();
    let chosen = format!(r#"{{"info":{{"name":"C"}},"auth":{auth}}}"#);
    store
        .save_collection(&*collection, chosen, doc.rev, None)
        .wait()
        .unwrap();
    assert_eq!(count(store, links), 1);
    let place = Place::in_collection(&*collection);
    let node = store.create_request(place, "Inherits").wait().unwrap().id;
    let tab = NewTab {
        id: "t1".into(),
        target_id: Some(node),
        ..NewTab::new(&*app.workspace, TabKind::Request)
    };
    store.open_tab(tab).wait().unwrap();
    let inherits = r#"{"name":"A","request":{"method":"GET","url":"http://a"}}"#;
    let context = store.send_context("t1", inherits).wait().unwrap();
    let auth = context.parents[0].doc.get("auth").unwrap();
    assert_eq!(token_in(&context, auth).as_deref(), Some("access-1"));
    assert_eq!(context.token.map(|token| token.id), Some(id));
    // The request has an authorization of its own.
    let own = request(r#"{"type":"noauth"}"#);
    let context = store.send_context("t1", own).wait().unwrap();
    assert!(context.token.is_none());

    let file = app.export(ExportSource::Collection(collection));
    let text = json::to_string(&file.doc);
    assert!(text.contains("oauth2"), "{text}");
    assert!(!text.contains(TOKEN_LINK), "{text}");
}
