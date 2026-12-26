#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Import and export through the handle: files go through the database and come back.

mod common;

use std::time::Instant;

use api_core::json::{self, Value};
use api_formats::variables::NewVariable;
use api_store::{
    Draft, ExportSource, GlobalsMode, ImportMode, ImportUndo, ItemId, LocalValue, NewTab,
    ScriptChange, ScriptValue, StoreError, StoreEvent, TabKind, Trust, VariableEdit, VariableOwner,
    VariableValue, collection, db,
};
use common::app::{
    App, collection_file, collection_id, collection_text, environment_id, parse, variable_file,
};
use common::{count, expect_event, files_with};

const NOWHERE: Vec<String> = Vec::new();

fn import_collection(app: &App, text: &str, mode: ImportMode) -> (String, ImportUndo) {
    let imported = app
        .store()
        .import_collection(&*app.workspace, collection_file(text), mode);
    let imported = imported.wait().unwrap();
    (collection_id(imported.item), imported.undo)
}

fn import_environment(app: &App, text: &str, mode: ImportMode) -> (String, ImportUndo) {
    let imported = app
        .store()
        .import_environment(&*app.workspace, variable_file(text), mode);
    let imported = imported.wait().unwrap();
    (environment_id(imported.item), imported.undo)
}

fn import_globals(app: &App, text: &str, mode: GlobalsMode) -> ImportUndo {
    let imported = app
        .store()
        .import_globals(&*app.workspace, variable_file(text), mode);
    let imported = imported.wait().unwrap();
    assert_eq!(imported.item, None);
    imported.undo
}

fn globals_of(app: &App) -> ExportSource {
    ExportSource::Globals {
        workspace_id: app.workspace.clone(),
    }
}

fn environment_text(name: &str, rows: &str) -> String {
    format!(
        r#"{{"id":"file-id","name":"{name}","values":[{rows}],"_postman_variable_scope":"environment"}}"#
    )
}

fn globals_text(rows: &str) -> String {
    format!(
        r#"{{"id":"file-id","name":"Work Globals","values":[{rows}],"_postman_variable_scope":"globals"}}"#
    )
}

/// Every place that can hold a secret, each with a text of its own. All of them start with
/// `sekret-`. A few are there twice, and `ID` is replaced with an id that the file must not reach.
const FULL: &str = r#"{
  "info": {"_postman_id": "c-1", "name": "Full", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
  "item": [{"name": "lost folder", "item": [{"request": {"auth": {"type": "bearer", "bearer": [{"key": "token", "value": "sekret-first-list"}]}}}],
            "variable": [{"key": "f", "value": "sekret-first-folder", "type": "secret"}]}],
  "auth": {"type": "oauth2", "oauth2": [
    {"key": "accessToken", "value": "sekret-access"}, {"key": "refreshToken", "value": "sekret-refresh"},
    {"key": "idToken", "value": "sekret-id-token"}, {"key": "code", "value": "sekret-code"},
    {"key": "codeVerifier", "value": "sekret-verifier"}, {"key": "code_verifier", "value": "sekret_verifier"},
    {"key": "tokenRequestParams", "value": [{"key": "a", "value": "sekret-param"}]},
    {"key": "clientId", "value": {"$secret": "ID"}}]},
  "item": [
    {"name": "Folder", "auth": {"type": "oauth1", "oauth1": [{"key": "verifier", "value": "sekret-oauth1"}]},
     "variable": [{"key": "in-folder", "value": "sekret-folder", "type": "secret"}],
     "item": [
       {"name": "Request", "id": "keep",
        "request": {"method": "GET", "url": "https://x/{{a}}",
          "auth": {"type": "basic", "basic": [{"key": "password", "value": {"$secret": "ID"}}, {"key": "password", "value": 12.50}]},
          "certificate": {"name": "c", "passphrase": "sekret-passphrase"},
          "proxy": {"host": "p", "password": "sekret-proxy"}},
        "response": [{"name": "OK", "code": 200, "auth": {"basic": [{"key": "password", "value": {"$secret": "ID"}}]},
          "originalRequest": {"method": "GET", "url": "https://x", "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "sekret-example"}]},
            "certificate": {"passphrase": "sekret-example-pass"}}}]}]},
    {"name": "Empty", "item": []}],
  "event": [{"listen": "test", "script": {"exec": ["pm.test('a')"]}}],
  "variable": [
    {"key": "plain", "value": "1", "extra": [null]},
    {"key": "hidden", "value": "sekret-variable", "type": "secret", "disabled": true},
    {"key": "marker", "value": {"$secret": "ID"}, "type": "secret"},
    {"key": "number", "value": 1e3, "type": "secret"},
    {"id": "only-an-id"}],
  "x-unknown": {"$secret": "ID"}
}"#;

#[test]
fn a_collection_comes_back_as_it_was_and_its_secrets_are_never_on_disk() {
    let mut app = App::new();
    let mine = app.environment("Mine");
    let mine = VariableOwner::Environment(mine);
    app.add(&mine, "password", "my-own-password", true);
    let LocalValue::Value(VariableValue::Secret(id)) = app.row(&mine, "password").local else {
        panic!("not sealed");
    };
    let text = FULL.replace("ID", &id);
    let events = app.store().events();
    let (collection, _) = import_collection(&app, &text, ImportMode::Add);
    expect_event(&events, |event| {
        *event
            == StoreEvent::CollectionsChanged {
                workspace_id: app.workspace.clone(),
            }
    });
    for restarted in [false, true] {
        if restarted {
            app.restart();
        }
        assert_eq!(files_with(app.dir.path(), "sekret-"), NOWHERE);
        assert_eq!(files_with(app.dir.path(), "sekret_"), NOWHERE);
        let export = app.export(ExportSource::Collection(collection.clone()));
        assert_eq!((&*export.name, export.unreadable), ("Full", 0));
        assert_eq!(export.has_local, [false; 5]);
        assert_eq!(json::to_string(&export.doc), json::to_string(&parse(&text)));
        assert!(!format!("{export:?}").contains("sekret"));
    }
    let row =
        "SELECT count(*) FROM collection WHERE origin = 'import' AND script_trust = 'untrusted'";
    assert_eq!(count(app.store(), row), 1);
    app.store()
        .wait(|s| {
            assert_eq!(db::integrity_problems(&s.conn)?, NOWHERE);
            Ok(())
        })
        .unwrap();
}

/// Only the last one counts, so all places get it back.
#[test]
fn a_secret_variable_with_two_values_keeps_the_one_that_counts() {
    let app = App::new();
    let rows = r#"{"key":"a","value":"sekret-old","type":"secret","value":"sekret-new"},
        {"key":"b","value":"sekret-old","value":"{{a}}","type":"secret"}"#;
    let text = collection_text("Twice", "", &format!(r#","variable":[{rows}]"#));
    let (id, _) = import_collection(&app, &text, ImportMode::Add);
    let (environment, _) =
        import_environment(&app, &environment_text("Twice", rows), ImportMode::Add);
    assert_eq!(files_with(app.dir.path(), "sekret-"), NOWHERE);
    for (source, list) in [
        (ExportSource::Collection(id), "variable"),
        (ExportSource::Environment(environment), "values"),
    ] {
        let export = app.export(source);
        let rows = json::to_string(export.doc.get(list).unwrap());
        assert_eq!(
            rows,
            r#"[{"key":"a","value":"sekret-new","type":"secret","value":"sekret-new"},{"key":"b","value":"{{a}}","value":"{{a}}","type":"secret"}]"#
        );
    }
}

#[test]
fn environments_and_globals_come_back_as_they_were() {
    let mut app = App::new();
    let rows = r#"{"key":"a","value":"1","type":"default","enabled":true},
        {"key":"b","value":"sekret-b","type":"secret","disabled":false,"y":[]},
        {"key":"c","value":{"$secret":"x"},"type":"secret","enabled":null},
        {"key":"d","value":{"$secret":"x"},"enabled":false},
        {"key":"e","value":"","type":"secret"}, {"key":"f"}"#;
    // The first list is only there for a file that was made by hand.
    let text = format!(
        r#"{{"values":[{{"key":"z","value":"sekret-z","type":"secret"}}],"name":"Dev","x":1E2,"values":[{rows}],"color":3,"_postman_variable_scope":"SCOPE","_postman_exported_at":"2024"}}"#
    );
    let environment = text.replace("SCOPE", "environment");
    let globals = text.replace("SCOPE", "globals");
    let (id, _) = import_environment(&app, &environment, ImportMode::Add);
    import_globals(&app, &globals, GlobalsMode::Replace);
    for restarted in [false, true] {
        if restarted {
            app.restart();
        }
        assert_eq!(files_with(app.dir.path(), "sekret-"), NOWHERE);
        for (source, text, name) in [
            (ExportSource::Environment(id.clone()), &environment, "Dev"),
            (globals_of(&app), &globals, "My Workspace"),
        ] {
            let export = app.export(source);
            assert_eq!(json::to_string(&export.doc), json::to_string(&parse(text)));
            assert_eq!((export.has_local, export.unreadable), (vec![false; 6], 0));
            assert_eq!(export.name, name);
        }
    }
    assert_eq!(app.active(), None, "an import does not choose");
    let nameless = r#"{"values":[],"_postman_variable_scope":"environment"}"#;
    let (nameless_id, _) = import_environment(&app, nameless, ImportMode::Add);
    assert_eq!(app.environment_names(), ["Dev", "Untitled"]);
    let export = app.export(ExportSource::Environment(nameless_id));
    assert_eq!(
        json::to_string(&export.doc),
        json::to_string(&parse(nameless))
    );
}

#[test]
fn a_file_of_the_other_kind_is_refused() {
    let app = App::new();
    let (store, workspace) = (app.store(), &*app.workspace);
    let globals = variable_file(&globals_text(""));
    let result = store.import_environment(workspace, globals, ImportMode::Add);
    assert!(matches!(result.wait(), Err(StoreError::Invalid(_))));
    let environment = variable_file(&environment_text("E", ""));
    let result = store.import_globals(workspace, environment, GlobalsMode::Merge);
    assert!(matches!(result.wait(), Err(StoreError::Invalid(_))));
}

fn open_tab(app: &App, id: &str, kind: TabKind, target: &str) {
    let tab = NewTab {
        id: id.into(),
        target_id: Some(target.into()),
        ..NewTab::new(&*app.workspace, kind)
    };
    app.store().open_tab(tab).wait().unwrap();
}

fn open_tabs(app: &App) -> Vec<String> {
    let session = app.store().session().wait().unwrap();
    session.tabs.into_iter().map(|tab| tab.id).collect()
}

#[test]
fn a_collection_is_replaced_and_brought_back() {
    let app = App::new();
    let store = app.store();
    let old_text = collection_text(
        "Shop",
        r#"{"name":"Old request","request":{"url":"https://old"}}"#,
        r#","variable":[{"key":"token","value":"","type":"secret"},{"key":"host","value":"a"},
            {"key":"gone","value":"b"},{"key":"unset","value":"c"},{"key":"gone","value":"d","disabled":true}]"#,
    );
    let (old, _) = import_collection(&app, &old_text, ImportMode::Add);
    let after = collection_text("After", "", "");
    import_collection(&app, &after, ImportMode::Add);
    let old_owner = VariableOwner::Collection(old.clone());
    app.set(&old_owner, "token", "local-sekret");
    app.set(&old_owner, "host", "local-host");
    let gone = app.rows(&old_owner)[2].id.clone();
    let edit = VariableEdit::Value {
        id: gone,
        value: "local-gone".into(),
    };
    app.change(&old_owner, edit);
    let unset = ScriptChange {
        owner: old_owner.clone(),
        key: "unset".into(),
        to: ScriptValue::Unset,
    };
    store.apply_script_changes(vec![unset]).wait().unwrap();
    store
        .trust_scripts(ItemId::Collection(old.clone()))
        .wait()
        .unwrap();
    open_tab(&app, "collection", TabKind::Collection, &old);
    let typed = Draft {
        tab_id: "collection".into(),
        doc: r#"{"info":{"name":"typed a moment ago"},"item":[]}"#.into(),
        trust: Trust::Trusted,
    };
    store.put_draft(typed, Instant::now()).unwrap();

    let new_text = collection_text(
        "Shop",
        r#"{"name":"New request","request":{"url":"https://new"}}"#,
        r#","variable":[{"key":"host","value":"a2"},{"key":"token","value":"sekret-shared"},{"key":"unset","value":"c2"}]"#,
    );
    let file = collection_file(&new_text);
    let lost = store.lost_local_values(
        &*app.workspace,
        Some(ItemId::Collection(old.clone())),
        file.variables(),
    );
    assert_eq!(lost.wait().unwrap(), ["gone"]);
    let events = store.events();
    let (new, undo) = import_collection(&app, &new_text, ImportMode::Replace(old.clone()));
    let old_item = ItemId::Collection(old.clone());
    expect_event(&events, |event| {
        matches!(event, StoreEvent::TabsChanged { .. })
    });
    expect_event(&events, |event| {
        *event
            == StoreEvent::Deleted {
                item: old_item.clone(),
            }
    });
    assert_eq!(
        app.collection_names(),
        ["Shop", "After"],
        "at the same place"
    );
    let new_owner = VariableOwner::Collection(new.clone());
    assert_eq!(
        app.table(&new_owner),
        ["host=local-host", "token*=local-sekret", "unset=(none)"]
    );
    assert_eq!(app.row(&new_owner, "unset").local, LocalValue::Unset);
    let shared = app.row(&new_owner, "token").shared.unwrap();
    assert_eq!(app.open(&shared), "sekret-shared");
    assert_eq!(files_with(app.dir.path(), "sekret"), NOWHERE);
    let trees = store.sidebar(&*app.workspace).wait().unwrap();
    assert!(trees[0].collection.untrusted, "the old one was trusted");
    assert_eq!(open_tabs(&app), NOWHERE);
    let export = app.export(ExportSource::Collection(new.clone()));
    assert_eq!(export.has_local, [true, true, false]);
    let result = store.export_document(ExportSource::Collection(old.clone()));
    assert!(matches!(result.wait(), Err(StoreError::NotFound(_))));
    let hits = |words: &str| {
        let hits = store.search(&*app.workspace, words, 10).wait().unwrap();
        hits.len()
    };
    assert_eq!((hits("Old request"), hits("New request")), (0, 1));

    store.undo_import(undo).wait().unwrap();
    expect_event(&events, |event| {
        *event
            == StoreEvent::Restored {
                item: old_item.clone(),
            }
    });
    assert_eq!((hits("Old request"), hits("New request")), (1, 0));
    assert_eq!(app.collection_names(), ["Shop", "After"]);
    assert_eq!(
        app.table(&old_owner),
        [
            "token*=local-sekret",
            "host=local-host",
            "gone=local-gone",
            "unset=(none)",
            "gone=d"
        ]
    );
    let trees = store.sidebar(&*app.workspace).wait().unwrap();
    assert_eq!(trees[0].collection.id, old);
    assert!(!trees[0].collection.untrusted);
    assert_eq!(open_tabs(&app), ["collection"]);
    let session = store.session().wait().unwrap();
    let draft = session.tabs[0].draft.as_ref().unwrap();
    assert!(draft.doc.contains("typed a moment ago"));
}

#[test]
fn replacing_the_active_environment_keeps_it_active_and_undo_too() {
    let app = App::new();
    let store = app.store();
    let old = app.environment("Dev");
    let other = app.environment("Other");
    let owner = VariableOwner::Environment(old.clone());
    app.add(&owner, "token", "local-sekret", true);
    app.add(&owner, "user", "local-user", false);
    let choose = |id: &str| store.set_active_environment(&*app.workspace, Some(id.into()));
    choose(&old).wait().unwrap();
    store
        .set_environment_color(&*old, Some("#112233".into()))
        .wait()
        .unwrap();
    open_tab(&app, "environment", TabKind::Environment, &old);
    let text = environment_text(
        "Dev",
        r#"{"key":"token","value":"sekret-shared","enabled":true},{"key":"new","value":"n"}"#,
    );
    let replace = || import_environment(&app, &text, ImportMode::Replace(old.clone()));
    let (new, undo) = replace();
    assert_eq!(app.active(), Some(new.clone()));
    let list = store.environments(&*app.workspace).wait().unwrap().list;
    assert_eq!(list[0].color.as_deref(), Some("#112233"));
    assert_eq!(app.environment_names(), ["Dev", "Other"]);
    let new_owner = VariableOwner::Environment(new);
    assert_eq!(app.table(&new_owner), ["token*=local-sekret", "new=n"]);
    assert_eq!(files_with(app.dir.path(), "sekret"), NOWHERE);
    assert_eq!(open_tabs(&app), NOWHERE);

    store.undo_import(undo).wait().unwrap();
    assert_eq!(app.active(), Some(old.clone()));
    assert_eq!(
        app.table(&owner),
        ["token*=local-sekret", "user=local-user"]
    );
    assert_eq!(app.environment_names(), ["Dev", "Other"]);
    assert_eq!(open_tabs(&app), ["environment"]);

    // What the user chose after the import stays, and so does what was undone by hand.
    let (new, undo) = replace();
    choose(&other).wait().unwrap();
    store.delete(ItemId::Environment(new)).wait().unwrap();
    store
        .restore(ItemId::Environment(old.clone()))
        .wait()
        .unwrap();
    store.undo_import(undo).wait().unwrap();
    assert_eq!(app.active(), Some(other));
    assert_eq!(app.environment_names(), ["Dev", "Other"]);
}

#[test]
fn globals_are_merged_by_key() {
    let app = App::new();
    let globals = app.globals();
    app.add(&globals, "token", "local-sekret", true);
    app.add(&globals, "keep", "mine", false);
    app.add(&globals, "both", "local", false);
    let before = app.table(&globals);
    let doc = app.export(globals_of(&app)).doc;
    let text = globals_text(
        r#"{"key":"both","value":"shared","description":"d"},{"key":"new","value":"n"},{"key":"token","value":"sekret-shared"}"#,
    );
    let events = app.store().events();
    let undo = import_globals(&app, &text, GlobalsMode::Merge);
    expect_event(&events, |event| {
        *event
            == StoreEvent::VariablesChanged {
                owner: globals.clone(),
            }
    });
    assert_eq!(
        app.table(&globals),
        ["token*=local-sekret", "keep=mine", "both=local", "new=n"]
    );
    let both = app.row(&globals, "both");
    assert_eq!(
        (&*both.description, app.open(&both.shared.unwrap())),
        ("d", "shared".into())
    );
    assert_eq!(files_with(app.dir.path(), "sekret"), NOWHERE);
    let export = app.export(globals_of(&app));
    assert_eq!(export.has_local, [true, true, true, false]);
    assert_eq!(
        export.doc.get("name").and_then(Value::as_str),
        Some("Globals")
    );

    app.add(&globals, "later", "stays", false);
    app.store().undo_import(undo).wait().unwrap();
    let mut expected = before;
    expected.push("later=stays".into());
    assert_eq!(app.table(&globals), expected);
    let later = app.row(&globals, "later").id;
    app.change(&globals, VariableEdit::Remove { id: later });
    assert_eq!(app.export(globals_of(&app)).doc, doc);
}

#[test]
fn globals_are_replaced_and_brought_back() {
    let mut app = App::new();
    let globals = app.globals();
    app.add(&globals, "token", "local-sekret", true);
    app.add(&globals, "gone", "mine", false);
    let before = (app.table(&globals), app.export(globals_of(&app)).doc);
    let text = globals_text(r#"{"key":"new","value":"n"},{"key":"token","value":"s"}"#);
    let new = variable_file(&text);
    let new: Vec<NewVariable> = new.rows().iter().map(NewVariable::from).collect();
    let lost = app.store().lost_local_values(&*app.workspace, None, new);
    assert_eq!(lost.wait().unwrap(), ["gone"]);
    let undo = import_globals(&app, &text, GlobalsMode::Replace);
    assert_eq!(app.table(&globals), ["new=n", "token*=local-sekret"]);
    let name = app.export(globals_of(&app)).doc;
    assert_eq!(
        name.get("name").and_then(Value::as_str),
        Some("Work Globals")
    );
    app.store().undo_import(undo).wait().unwrap();
    assert_eq!(
        (app.table(&globals), app.export(globals_of(&app)).doc),
        before
    );
    // The rows of the import are gone for good at the next start, the old ones are not.
    app.restart();
    assert_eq!(app.table(&globals), before.0);
    assert_eq!(
        count(
            app.store(),
            "SELECT count(*) FROM variable WHERE removed = 1"
        ),
        0
    );
}

#[test]
fn while_the_keychain_is_locked_secrets_of_a_file_wait_in_memory() {
    let mut app = App::locked();
    let only_in_memory = |app: &App| {
        let status = app.store().secrets_status().wait().unwrap();
        status.only_in_memory
    };
    // A file that can't be stored leaves nothing in memory either.
    let fail = "CREATE TRIGGER fail BEFORE INSERT ON example BEGIN SELECT RAISE(ABORT, 'no'); END";
    app.run(fail);
    let file = collection_file(FULL);
    let result = app
        .store()
        .import_collection(&*app.workspace, file, ImportMode::Add);
    assert!(result.wait().is_err());
    assert!(!only_in_memory(&app));
    app.run("DROP TRIGGER fail");

    let (id, _) = import_collection(&app, FULL, ImportMode::Add);
    let rows = r#"{"key":"a","value":"sekret-environment","type":"secret"}"#;
    let (environment, _) = import_environment(&app, &environment_text("E", rows), ImportMode::Add);
    import_globals(&app, &globals_text(rows), GlobalsMode::Merge);
    assert!(only_in_memory(&app));
    assert_eq!(files_with(app.dir.path(), "sekret"), NOWHERE);
    // The values can be used and even exported before that.
    let export = app.export(ExportSource::Collection(id.clone()));
    assert_eq!((export.doc, export.unreadable), (parse(FULL), 0));

    app.unlock();
    assert!(!only_in_memory(&app));
    app.restart();
    assert_eq!(files_with(app.dir.path(), "sekret"), NOWHERE);
    let export = app.export(ExportSource::Collection(id));
    assert_eq!((export.doc, export.unreadable), (parse(FULL), 0));
    let owner = VariableOwner::Environment(environment);
    assert_eq!(app.table(&owner), ["a*=sekret-environment"]);
    assert_eq!(app.table(&app.globals()), ["a*=sekret-environment"]);
}

/// Everything in the tables that an import writes to.
fn snapshot(app: &App) -> Vec<String> {
    let tables = [
        "workspace",
        "collection",
        "node",
        "example",
        "environment",
        "variable",
        "secret",
        "tab",
        "draft",
        "node_search",
    ];
    let read = app.store().wait(move |s| {
        let mut all = Vec::new();
        for table in tables {
            let mut statement = s
                .conn
                .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))?;
            let columns = statement.column_count();
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let mut line = table.to_owned();
                for column in 0..columns {
                    line.push_str(&format!("|{:?}", row.get_ref(column)?));
                }
                all.push(line);
            }
        }
        Ok(all)
    });
    read.unwrap()
}

#[test]
fn an_import_that_fails_leaves_nothing_behind() {
    let app = App::new();
    let (store, workspace) = (app.store(), &*app.workspace);
    let (collection, _) = import_collection(&app, FULL, ImportMode::Add);
    let environment = app.environment("E");
    let owner = VariableOwner::Environment(environment.clone());
    app.add(&owner, "a", "local", false);
    app.add(&app.globals(), "a", "local", true);
    store
        .set_active_environment(workspace, Some(environment.clone()))
        .wait()
        .unwrap();
    open_tab(&app, "t", TabKind::Collection, &collection);
    let rows = r#"{"key":"a","value":"sekret","type":"secret"},{"key":"bad","value":"1"}"#;
    let before = snapshot(&app);
    let imports = || {
        let file_text = collection_text(
            "New",
            r#"{"name":"r","request":"https://x","response":[{"name":"e"}]}"#,
            &format!(r#","variable":[{rows}]"#),
        );
        let new = || collection_file(&file_text);
        let file = || variable_file(&environment_text("New", rows));
        let globals = || variable_file(&globals_text(rows));
        let replace = |id: &str| ImportMode::Replace(id.into());
        let results = [
            store.import_collection(workspace, new(), ImportMode::Add),
            store.import_collection(workspace, new(), replace(&collection)),
            store.import_environment(workspace, file(), ImportMode::Add),
            store.import_environment(workspace, file(), replace(&environment)),
            store.import_globals(workspace, globals(), GlobalsMode::Merge),
            store.import_globals(workspace, globals(), GlobalsMode::Replace),
        ];
        results.map(|result| result.wait().is_err())
    };
    // The last row that every import writes.
    app.run(
        "CREATE TRIGGER fail BEFORE INSERT ON variable WHEN new.key = 'bad'
         BEGIN SELECT RAISE(ABORT, 'no'); END",
    );
    assert_eq!(imports(), [true; 6]);
    assert_eq!(snapshot(&app), before);
    // The step after the rows of the new one: the old one goes to the trash.
    app.run(
        "DROP TRIGGER fail;
         CREATE TRIGGER fail BEFORE UPDATE OF deleted_at ON environment
         BEGIN SELECT RAISE(ABORT, 'no'); END;
         CREATE TRIGGER fail2 BEFORE UPDATE OF closed_at ON tab
         BEGIN SELECT RAISE(ABORT, 'no'); END",
    );
    let text = environment_text("New", rows);
    let replace = ImportMode::Replace(environment.clone());
    let result = store.import_environment(workspace, variable_file(&text), replace);
    assert!(result.wait().is_err());
    let file = collection_file(FULL);
    let result = store.import_collection(workspace, file, ImportMode::Replace(collection.clone()));
    assert!(result.wait().is_err());
    assert_eq!(snapshot(&app), before);
    app.run("DROP TRIGGER fail; DROP TRIGGER fail2");

    // Ids that are not there, or not of this kind.
    for (workspace, old) in [
        (workspace, "nothing"),
        ("nothing", &*collection),
        (workspace, &*environment),
        (workspace, app.globals().id()),
    ] {
        let mode = || ImportMode::Replace(old.into());
        if old != environment {
            let result = store.import_environment(workspace, variable_file(&text), mode());
            assert!(
                matches!(result.wait(), Err(StoreError::NotFound(_))),
                "{old}"
            );
        }
        let result = store.import_collection(workspace, collection_file(FULL), mode());
        assert!(
            matches!(result.wait(), Err(StoreError::NotFound(_))),
            "{old}"
        );
    }
    let result = store.import_collection("nothing", collection_file(FULL), ImportMode::Add);
    assert!(matches!(result.wait(), Err(StoreError::NotFound(_))));
    let result = store.import_globals(
        "nothing",
        variable_file(&globals_text("")),
        GlobalsMode::Merge,
    );
    assert!(matches!(result.wait(), Err(StoreError::NotFound(_))));
    assert_eq!(snapshot(&app), before);
}

#[test]
fn an_undo_takes_away_what_was_only_added() {
    let app = App::new();
    let store = app.store();
    let text = collection_text("Added", "", "");
    let (collection, undo) = import_collection(&app, &text, ImportMode::Add);
    let environment = r#"{"name":"E","values":[{"key":"a","value":"1"}]}"#;
    let (environment, other) = import_environment(&app, environment, ImportMode::Add);
    for undo in [undo, other] {
        store.undo_import(undo.clone()).wait().unwrap();
        // The item is gone already, by hand or by an undo before this one.
        store.undo_import(undo).wait().unwrap();
    }
    let trees = store.sidebar(&*app.workspace).wait().unwrap();
    assert!(trees.iter().all(|tree| tree.collection.id != collection));
    let all = store.environments(&*app.workspace).wait().unwrap().list;
    assert!(all.iter().all(|row| row.id != environment));
}

#[test]
fn an_undo_that_can_not_bring_the_old_one_back_changes_nothing() {
    let app = App::new();
    let text = collection_text("C", "", "");
    let (old, _) = import_collection(&app, &text, ImportMode::Add);
    let (_, undo) = import_collection(&app, &text, ImportMode::Replace(old.clone()));
    app.store()
        .wait(move |s| {
            let tx = s.conn.transaction()?;
            api_store::trash::purge_collection(&tx, &old)?;
            Ok(tx.commit()?)
        })
        .unwrap();
    let before = snapshot(&app);
    let result = app.store().undo_import(undo).wait();
    assert!(matches!(result, Err(StoreError::NotFound(_))));
    assert_eq!(snapshot(&app), before);
    assert_eq!(app.collection_names(), ["C"]);
}

#[test]
fn names_that_lead_to_a_secret_are_found_without_opening_one() {
    let app = App::new();
    let globals = app.globals();
    let names = |app: &App| {
        let names = app.store().secret_names(&*app.workspace).wait().unwrap();
        let sorted = |set: std::collections::HashSet<String>| {
            let mut names: Vec<String> = set.into_iter().collect();
            names.sort();
            names.join(" ")
        };
        (sorted(names.environment), sorted(names.globals))
    };
    assert_eq!(names(&app), (String::new(), String::new()));
    for (key, value, secret) in [
        ("g-secret", "s", true),
        ("g-far", "x{{g-near}}", false),
        ("g-near", "{{g-secret}}", false),
        ("g-plain", "1", false),
        ("hidden", "s", true),
        ("g-to-environment", "{{e-secret}}", false),
        ("again", "s", true),
        ("again", "plain now", false),
    ] {
        app.add(&globals, key, value, secret);
    }
    assert_eq!(
        names(&app),
        (String::new(), "g-far g-near g-secret hidden".into())
    );
    let environment = app.environment("E");
    let owner = VariableOwner::Environment(environment.clone());
    for (key, value, secret) in [
        ("e-secret", "s", true),
        ("e-nested", "{{g-{{part}}}}", false),
        ("part", "near", false),
        ("hidden", "not secret here", false),
        ("off", "s", true),
        ("circle", "{{circle}}{{e-secret}}", false),
    ] {
        app.add(&owner, key, value, secret);
    }
    let id = app.row(&owner, "off").id;
    app.change(&owner, VariableEdit::Enabled { id, on: false });
    assert_eq!(names(&app).0, "", "the environment is not active");
    app.store()
        .set_active_environment(&*app.workspace, Some(environment))
        .wait()
        .unwrap();
    assert_eq!(
        names(&app),
        (
            "circle e-nested e-secret".into(),
            "g-far g-near g-secret g-to-environment".into()
        )
    );
}

#[test]
fn an_export_tells_what_is_local_and_what_can_not_be_read() {
    let app = App::new();
    let text = collection_text(
        "C",
        r#"{"name":"stays","request":{"auth":{"type":"basic","basic":[{"key":"password","value":"p"}]}}},{"name":"goes","request":"x"}"#,
        r#","variable":[{"key":"a","value":"1"},{"key":"s","value":"sekret","type":"secret"}]"#,
    );
    let (id, _) = import_collection(&app, &text, ImportMode::Add);
    let owner = VariableOwner::Collection(id.clone());
    app.add(&owner, "local only", "sekret-local", false);
    app.add(&owner, "removed", "x", false);
    let removed = app.row(&owner, "removed").id;
    app.change(&owner, VariableEdit::Remove { id: removed });
    let trees = app.store().sidebar(&*app.workspace).wait().unwrap();
    let goes = trees[0]
        .nodes
        .iter()
        .find(|row| row.name.as_deref() == Some("goes"));
    app.store()
        .delete(ItemId::Node(goes.unwrap().id.clone()))
        .wait()
        .unwrap();
    let export = app.export(ExportSource::Collection(id.clone()));
    assert_eq!(export.has_local, [false, false, true]);
    let shown = json::to_string(&export.doc);
    assert!(
        shown.contains(r#"{"key":"local only","value":"","type":"string"}"#),
        "{shown}"
    );
    assert!(
        !shown.contains("goes") && !shown.contains("sekret-local") && !shown.contains("removed")
    );

    app.run("UPDATE secret SET ciphertext = x'00'");
    let export = app.export(ExportSource::Collection(id));
    assert_eq!(export.unreadable, 2);
    let shown = json::to_string(&export.doc);
    assert!(
        shown.contains(r#"{"key":"password","value":""}"#),
        "{shown}"
    );
    assert!(
        shown.contains(r#"{"key":"s","value":"","type":"secret"}"#),
        "{shown}"
    );
}

#[test]
fn debug_output_holds_no_value() {
    let app = App::new();
    app.add(&app.globals(), "a", "x", false);
    let doc = r#"{"name":"sekret","values":[],"_postman_variable_scope":"globals"}"#;
    import_globals(&app, doc, GlobalsMode::Replace);
    let undo = import_globals(&app, doc, GlobalsMode::Replace);
    let shown = format!("{undo:?} {:?}", app.export(globals_of(&app)));
    assert!(!shown.contains("sekret"), "{shown}");
}

/// Prints how long the big commands take. NFR-03 allows a second for the import.
/// `cargo test --release -p api-store --test transfer -- --ignored --nocapture times`
#[test]
#[ignore = "measures time"]
fn times() {
    let app = App::new();
    let text = common::generate::collection_with_bodies("Big", 2_000, 2_000, 2_000);
    // Every generated request has a script.
    let without = text.replace(r#""script""#, r#""x-none""#);
    for (name, text) in [("without scripts", without), ("with scripts", text)] {
        let file = collection_file(&text);
        let start = Instant::now();
        let (id, _) = import_collection(&app, &text, ImportMode::Add);
        println!(
            "{name}: {} KB, import with parsing {:?}",
            text.len() / 1000,
            start.elapsed()
        );
        let start = Instant::now();
        let mode = ImportMode::Replace(id);
        let imported = app.store().import_collection(&*app.workspace, file, mode);
        let id = collection_id(imported.wait().unwrap().item);
        println!("  replace {:?}", start.elapsed());
        let start = Instant::now();
        app.export(ExportSource::Collection(id.clone()));
        println!("  export {:?}", start.elapsed());
        let start = Instant::now();
        let list = app.store().scripts_of(ItemId::Collection(id.clone()));
        let scripts = list.wait().unwrap().scripts.len();
        println!("  {scripts} scripts listed {:?}", start.elapsed());
        let id_too = id.clone();
        let (new, plain) = app
            .store()
            .wait(move |s| {
                let mut best = [f64::MAX; 2];
                for _ in 0..20 {
                    let start = Instant::now();
                    assert!(collection::load_tree(&s.conn, &id)?.len() >= 2_000);
                    best[0] = best[0].min(start.elapsed().as_secs_f64());
                    let start = Instant::now();
                    let mut statement = s.conn.prepare_cached(
                        "SELECT id, parent_id, kind, name, method, url_text, script_trust
                         FROM node WHERE collection_id = ?1 AND deleted_at IS NULL
                         ORDER BY parent_id, sort_key, pk",
                    )?;
                    let rows = statement.query_map([&id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, Option<String>>(5)?,
                        ))
                    })?;
                    assert!(rows.count() >= 2_000);
                    best[1] = best[1].min(start.elapsed().as_secs_f64());
                }
                Ok((best[0], best[1]))
            })
            .unwrap();
        println!(
            "  tree {:.2} ms, without has_scripts {:.2} ms",
            new * 1e3,
            plain * 1e3
        );
        app.store()
            .delete(ItemId::Collection(id_too))
            .wait()
            .unwrap();
    }
}
