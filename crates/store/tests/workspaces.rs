#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Several workspaces: nothing of one is seen in another, and a deleted one is gone.

mod common;

use std::time::Instant;

use api_store::{
    BodySource, CookieEdit, CookieId, Draft, HistoryOutcome, ImportMode, NewHistory, NewResponse,
    ResponseTimes, SecretText, SendOrigin, StoreError, StoreEvent, StoreHandle, StoredCookie,
    TokenInput, TokenValues, Trust, VariableEdit, VariableOwner, WorkspaceSize, new_id,
};
use common::app::{App, collection_file, collection_id, collection_text};
use common::{count, expect_event, files_with, open_tab, request_with};

fn names(store: &StoreHandle) -> Vec<String> {
    let all = store.workspaces().wait().unwrap();
    all.into_iter().map(|workspace| workspace.name).collect()
}

/// One of everything that a workspace can hold. Every text and every secret has `word`.
fn fill(store: &StoreHandle, workspace: &str, word: &str) {
    let token = format!("{word}-token");
    let items = request_with(&token, &format!("https://{word}.example.com/a"));
    let text = collection_text(&format!("{word} API"), &items, "");
    let file = collection_file(&text);
    let imported = store.import_collection(workspace, file, ImportMode::Add);
    let collection = collection_id(imported.wait().unwrap().item);
    store
        .set_sidebar_expanded(workspace, vec![collection])
        .wait()
        .unwrap();

    let environment = store.create_environment(workspace, format!("{word} staging"));
    let environment = environment.wait().unwrap().id;
    store
        .set_active_environment(workspace, Some(environment.clone()))
        .wait()
        .unwrap();
    let globals = store.environments(workspace).wait().unwrap().globals;
    for (owner, secret) in [(environment, true), (globals, false)] {
        let add = VariableEdit::Add {
            id: new_id(),
            key: format!("{word}_key"),
            value: format!("{word} value"),
            secret,
        };
        let owner = VariableOwner::Environment(owner);
        store.change_variables(owner, vec![add]).wait().unwrap();
    }

    let tab = format!("tab-of-{word}");
    open_tab(store, &tab, workspace);
    store.put_draft(draft(&tab, word), Instant::now()).unwrap();

    let sent = NewHistory {
        origin: SendOrigin {
            workspace_id: workspace.into(),
            tab_id: tab,
            node_id: None,
            environment_id: None,
            trust: Trust::Trusted,
        },
        at: 1,
        method: "GET".into(),
        url_display: format!("https://{word}.example.com/sent"),
        outcome: HistoryOutcome::Completed,
        status: Some(200),
        duration_ms: None,
        size_bytes: None,
        doc: request_with(&token, "https://x"),
        response: Some(NewResponse {
            reason: "OK".into(),
            headers: vec![("Set-Cookie".into(), format!("sid={word}"))],
            times: ResponseTimes::default(),
            complete: true,
            content_type: None,
        }),
        body: Some(BodySource::Memory(Box::new(format!("{word} body")))),
    };
    let added = store.add_history(sent).wait().unwrap();
    assert!(added.body_problem.is_none());

    let cookie = StoredCookie {
        id: CookieId {
            domain: format!("{word}.example.com"),
            path: "/".into(),
            name: "sid".into(),
        },
        value: SecretText::new(format!("{word} cookie")),
        expires_at: None,
        attributes: "{}".into(),
    };
    store
        .apply_cookie_changes(workspace, vec![CookieEdit::Put(cookie)])
        .wait()
        .unwrap();
    store
        .add_cookie_script_domain(workspace, &format!("{word}.example.com"))
        .wait()
        .unwrap();
    let token = TokenInput {
        name: format!("{word} token"),
        values: TokenValues {
            access: SecretText::new(token),
            refresh: None,
            id_token: None,
            token_type: "Bearer".into(),
            scope: None,
            expires_at: None,
            obtained_at: 1,
        },
        renewal: None,
        replaces: None,
    };
    store.save_token(workspace, token).wait().unwrap();
}

fn draft(tab: &str, word: &str) -> Draft {
    Draft {
        tab_id: tab.to_owned(),
        doc: request_with(&format!("{word}-draft"), &format!("https://{word}.unsaved")),
        trust: Trust::Trusted,
    }
}

#[test]
fn workspaces_are_made_renamed_and_listed() {
    let app = App::new();
    let store = app.store();
    let events = store.events();
    assert_eq!(names(store).len(), 1);
    let second = store.create_workspace("  Client B ").wait().unwrap();
    expect_event(&events, |event| *event == StoreEvent::WorkspacesChanged);
    assert_eq!(names(store)[1], "Client B");
    // It is ready to be used: globals are there, and nothing else.
    let environments = store.environments(&*second).wait().unwrap();
    assert!(environments.list.is_empty() && !environments.globals.is_empty());

    store.rename_workspace(&*second, "Client C").wait().unwrap();
    expect_event(&events, |event| *event == StoreEvent::WorkspacesChanged);
    assert_eq!(names(store)[1], "Client C");

    let no_name = store.create_workspace(" \t").wait();
    assert!(matches!(no_name, Err(StoreError::Invalid(_))));
    let no_name = store.rename_workspace(&*second, "").wait();
    assert!(matches!(no_name, Err(StoreError::Invalid(_))));
    let missing = store.rename_workspace("missing", "X").wait();
    assert!(matches!(missing, Err(StoreError::NotFound(_))));
    assert_eq!(names(store).len(), 2);
}

#[test]
fn a_workspace_sees_only_what_is_its_own() {
    let app = App::new();
    let store = app.store();
    let second = store.create_workspace("Second").wait().unwrap();
    fill(store, &app.workspace, "firstword");
    fill(store, &second, "secondword");
    for (workspace, own) in [(&*app.workspace, "firstword"), (&*second, "secondword")] {
        let trees = store.sidebar(workspace).wait().unwrap();
        assert_eq!(trees.len(), 1);
        assert_eq!(trees[0].collection.name, format!("{own} API"));
        let environments = store.environments(workspace).wait().unwrap();
        assert_eq!(environments.list.len(), 1);
        assert_eq!(environments.active, Some(environments.list[0].id.clone()));
        let globals = VariableOwner::Environment(environments.globals);
        let globals = store.variables(globals).wait().unwrap();
        assert_eq!(globals.len(), 1);
        assert_eq!(globals[0].key, format!("{own}_key"));
        let cookies = store.cookies(workspace).wait().unwrap();
        assert_eq!(cookies.cookies.len(), 1);
        assert_eq!(store.tokens(workspace).wait().unwrap().len(), 1);
        for word in ["firstword", "secondword"] {
            let hits = store.search(workspace, word, 10).wait().unwrap();
            assert_eq!(hits.len(), usize::from(word == own), "{word} in {own}");
        }
        let size = store.workspace_size(workspace).wait().unwrap();
        let all = WorkspaceSize {
            collections: 1,
            requests: 1,
            environments: 1,
            history: 1,
            unsaved: 1,
        };
        assert_eq!(size, all);
    }
}

#[test]
fn a_deleted_workspace_leaves_nothing_behind() {
    let mut app = App::new();
    let store = app.store().clone();
    let second = store.create_workspace("Secondword").wait().unwrap();
    fill(&store, &app.workspace, "firstword");
    store.flush_drafts().wait().unwrap();
    let secrets = count(&store, "SELECT count(*) FROM secret");
    let bodies = count(&store, "SELECT count(*) FROM response_body");
    fill(&store, &second, "secondword");
    // Not on disk yet when the workspace goes.
    let late = draft("tab-of-secondword", "secondword");
    store.put_draft(late, Instant::now()).unwrap();

    let events = store.events();
    store.delete_workspace(&*second).wait().unwrap();
    expect_event(&events, |event| *event == StoreEvent::WorkspacesChanged);
    assert_eq!(names(&store).len(), 1);
    assert_eq!(count(&store, "SELECT count(*) FROM secret"), secrets);
    assert_eq!(count(&store, "SELECT count(*) FROM response_body"), bodies);
    store.flush_drafts().wait().unwrap();
    let hits = store.search(&*app.workspace, "firstword", 10).wait();
    assert_eq!(hits.unwrap().len(), 1);

    app.quit();
    let nowhere: Vec<String> = Vec::new();
    assert_eq!(files_with(app.dir.path(), "secondword"), nowhere);
    assert_eq!(files_with(app.dir.path(), "Secondword"), nowhere);
    assert_eq!(files_with(app.dir.path(), &second), nowhere);
    assert!(!files_with(app.dir.path(), "firstword").is_empty());
}

#[test]
fn the_last_workspace_stays() {
    let app = App::new();
    let store = app.store();
    let refused = store.delete_workspace(&*app.workspace).wait();
    assert!(matches!(refused, Err(StoreError::Invalid(_))));
    let missing = store.delete_workspace("missing").wait();
    assert!(matches!(missing, Err(StoreError::NotFound(_))));
    assert_eq!(names(store).len(), 1);
}
