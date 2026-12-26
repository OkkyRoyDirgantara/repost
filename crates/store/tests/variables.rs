#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Environments, variables and saved responses, through the handle only.

mod common;

use std::sync::Arc;

use api_store::{
    ItemId, LocalValue, NewTab, Parent, Place, Position, Running, StoreError, StoreEvent,
    StoreHandle, TabKind, VariableEdit, VariableOwner, VariableRow, VariableValue, db, new_id,
};
use common::{FakeKeychain, Mood, count, expect_event, files_with, start_unlocked};

struct App {
    dir: tempfile::TempDir,
    keys: Arc<FakeKeychain>,
    running: Option<Running>,
    workspace: String,
}

impl App {
    fn new() -> Self {
        let (dir, keys) = (common::folder(), Arc::new(FakeKeychain::default()));
        let running = start_unlocked(dir.path(), &keys);
        Self {
            workspace: running.startup.workspace_id.clone(),
            running: Some(running),
            dir,
            keys,
        }
    }

    fn store(&self) -> &StoreHandle {
        &self.running.as_ref().unwrap().store
    }

    fn quit(&mut self) {
        let running = self.running.take().unwrap();
        running.store.shutdown().unwrap();
    }

    fn restart(&mut self) {
        self.quit();
        self.running = Some(start_unlocked(self.dir.path(), &self.keys));
    }

    fn environment(&self, name: &str) -> VariableOwner {
        let row = self.store().create_environment(&*self.workspace, name);
        VariableOwner::Environment(row.wait().unwrap().id)
    }

    fn change(&self, owner: &VariableOwner, edit: VariableEdit) -> Option<VariableRow> {
        let rows = self.store().change_variables(owner.clone(), vec![edit]);
        rows.wait().unwrap().pop()
    }

    fn add(&self, owner: &VariableOwner, key: &str, value: &str, secret: bool) -> String {
        let id = new_id();
        let edit = VariableEdit::Add {
            id: id.clone(),
            key: key.into(),
            value: value.into(),
            secret,
        };
        assert_eq!(self.change(owner, edit).unwrap().id, id);
        id
    }

    fn rows(&self, owner: &VariableOwner) -> Vec<VariableRow> {
        self.store().variables(owner.clone()).wait().unwrap()
    }

    fn row(&self, owner: &VariableOwner, id: &str) -> VariableRow {
        let rows = self.rows(owner);
        rows.into_iter().find(|row| row.id == id).unwrap()
    }

    /// The value that counts, opened.
    fn value(&self, owner: &VariableOwner, id: &str) -> Option<String> {
        Some(match self.row(owner, id).value()? {
            VariableValue::Text(text) => text.clone(),
            VariableValue::Secret(id) => {
                let secret = self.store().open_secret(&**id).wait().unwrap();
                secret.as_str().to_owned()
            }
        })
    }

    fn globals(&self) -> VariableOwner {
        let environments = self.store().environments(&*self.workspace).wait().unwrap();
        VariableOwner::Environment(environments.globals)
    }
}

fn text(value: &str) -> VariableValue {
    VariableValue::Text(value.into())
}

#[test]
fn environments_live_in_the_list_until_they_are_deleted() {
    let mut app = App::new();
    let list = |app: &App| -> Vec<(String, Option<String>)> {
        let all = app.store().environments(&*app.workspace).wait().unwrap();
        all.list.into_iter().map(|e| (e.name, e.color)).collect()
    };
    assert_eq!(list(&app), []);
    let staging = app.environment("Staging");
    app.environment("Production");
    let events = app.store().events();
    app.store()
        .rename(ItemId::Environment(staging.id().into()), "Test server")
        .wait()
        .unwrap();
    expect_event(&events, |event| {
        *event
            == StoreEvent::EnvironmentsChanged {
                workspace_id: app.workspace.clone(),
            }
    });
    let store = app.store();
    let color = |color: &str| store.set_environment_color(staging.id(), Some(color.into()));
    color("#1D56B3").wait().unwrap();
    for wrong in ["red", "#12345", "#12345G", "#1234567", "#ä1234"] {
        assert!(color(wrong).wait().is_err(), "{wrong}");
    }
    let copy = store.duplicate_environment(staging.id()).wait().unwrap();
    assert_eq!(copy.name, "Test server Copy");
    let blue = Some("#1D56B3".to_owned());
    let expected = [
        ("Test server".to_owned(), blue.clone()),
        ("Test server Copy".to_owned(), blue),
        ("Production".to_owned(), None),
    ];
    assert_eq!(list(&app), expected);
    app.restart();
    assert_eq!(list(&app), expected);
    let startup = &app.running.as_ref().unwrap().startup;
    assert_eq!(startup.environments.list.len(), 3);
    // The name and nothing else changed in the document that an export starts from.
    let doc = app.store().wait(move |s| {
        Ok(s.conn.query_row(
            "SELECT doc FROM environment WHERE name = 'Production'",
            [],
            |row| row.get::<_, String>(0),
        )?)
    });
    let doc = doc.unwrap();
    assert!(
        doc.contains(r#""name":"Production","values":[],"_postman_variable_scope":"environment""#)
    );
}

#[test]
fn the_active_environment_comes_back_with_undo() {
    let mut app = App::new();
    let staging = app.environment("Staging");
    let other = app.environment("Other");
    let active = |app: &App| {
        let all = app.store().environments(&*app.workspace).wait().unwrap();
        all.active
    };
    let choose = |app: &App, owner: Option<&VariableOwner>| {
        let id = owner.map(|owner| owner.id().to_owned());
        app.store()
            .set_active_environment(&*app.workspace, id)
            .wait()
    };
    assert_eq!(active(&app), None);
    choose(&app, Some(&staging)).unwrap();
    app.restart();
    assert_eq!(active(&app).as_deref(), Some(staging.id()));

    let item = ItemId::Environment(staging.id().into());
    app.store().delete(item.clone()).wait().unwrap();
    assert_eq!(active(&app), None);
    assert!(choose(&app, Some(&staging)).is_err());
    app.store().restore(item.clone()).wait().unwrap();
    assert_eq!(active(&app).as_deref(), Some(staging.id()));

    // Another choice in between counts.
    app.store().delete(item.clone()).wait().unwrap();
    choose(&app, Some(&other)).unwrap();
    app.store().restore(item).wait().unwrap();
    assert_eq!(active(&app).as_deref(), Some(other.id()));
    choose(&app, None).unwrap();
    assert_eq!(active(&app), None);
    // The globals are no environment that can be chosen, renamed or deleted.
    let globals = app.globals();
    assert!(choose(&app, Some(&globals)).is_err());
    let globals = ItemId::Environment(globals.id().into());
    assert!(app.store().delete(globals.clone()).wait().is_err());
    assert!(app.store().rename(globals, "x").wait().is_err());
}

#[test]
fn a_deleted_environment_closes_its_tab_until_undo() {
    let app = App::new();
    let staging = app.environment("Staging");
    let store = app.store();
    let tab = |kind, target: &str| {
        let tab = NewTab::new(&*app.workspace, kind).showing(target, 1);
        let id = tab.id.clone();
        store.open_tab(tab).wait().unwrap();
        id
    };
    let environment = tab(TabKind::Environment, staging.id());
    let globals = tab(TabKind::Globals, app.globals().id());
    let shown = || {
        let tabs = store.tabs(&*app.workspace).wait().unwrap();
        tabs.iter()
            .map(|tab| {
                let target = tab.target.as_ref().unwrap();
                (tab.id.clone(), target.name.clone().unwrap())
            })
            .collect::<Vec<_>>()
    };
    let both = [
        (environment.clone(), "Staging".to_owned()),
        (globals.clone(), "Globals".to_owned()),
    ];
    assert_eq!(shown(), both);
    let item = ItemId::Environment(staging.id().into());
    let deleted = store.delete(item.clone()).wait().unwrap();
    assert_eq!(deleted.closed_tabs, std::slice::from_ref(&environment));
    assert_eq!(shown(), both[1..]);
    assert!(store.variables(staging.clone()).wait().is_err());
    let last = store.last_deleted(&*app.workspace).wait().unwrap().unwrap();
    assert_eq!((last.item, last.name.as_deref()), (item, Some("Staging")));
    let restored = store.restore_last_deleted(&*app.workspace).wait().unwrap();
    assert_eq!(restored.unwrap().reopened_tabs, [environment]);
    assert_eq!(shown(), both);
}

#[test]
fn a_local_value_hides_the_shared_one() {
    let mut app = App::new();
    let owner = app.environment("Staging");
    let id = app.add(&owner, "host", "local.test", false);
    let row = app.row(&owner, &id);
    assert_eq!(
        (row.shared, row.local),
        (None, LocalValue::Value(text("local.test")))
    );

    let edit = |edit: VariableEdit| app.change(&owner, edit).unwrap();
    let row = edit(VariableEdit::Share { id: id.clone() });
    assert_eq!(
        (row.shared.clone(), row.local.clone()),
        (Some(text("local.test")), LocalValue::None)
    );
    assert!(row.is_shared());
    let row = edit(VariableEdit::Value {
        id: id.clone(),
        value: "mine.test".into(),
    });
    assert_eq!(row.value(), Some(&text("mine.test")));
    assert_eq!(row.shared, Some(text("local.test")));
    let row = edit(VariableEdit::Reset { id: id.clone() });
    assert_eq!(row.value(), Some(&text("local.test")));
    edit(VariableEdit::Key {
        id: id.clone(),
        key: "server".into(),
    });
    edit(VariableEdit::Description {
        id: id.clone(),
        text: "Where it runs".into(),
    });
    edit(VariableEdit::Enabled {
        id: id.clone(),
        on: false,
    });
    let expected = VariableRow {
        id: id.clone(),
        key: "server".into(),
        enabled: false,
        secret: false,
        description: "Where it runs".into(),
        shared: Some(text("local.test")),
        local: LocalValue::None,
        from_script: false,
    };
    assert_eq!(app.rows(&owner), std::slice::from_ref(&expected));
    app.restart();
    assert_eq!(app.rows(&owner), [expected]);
    // What an export gets.
    let doc: String = app
        .store()
        .wait(|s| {
            Ok(s.conn
                .query_row("SELECT doc FROM variable", [], |row| row.get(0))?)
        })
        .unwrap();
    assert_eq!(
        doc,
        r#"{"key":"server","value":"local.test","type":"default","enabled":false,"description":"Where it runs"}"#
    );
}

#[test]
fn a_secret_is_never_written_as_text() {
    let mut app = App::new();
    let owner = app.environment("Staging");
    let id = app.add(&owner, "token", "geheim-1", true);
    assert!(matches!(
        app.row(&owner, &id).local,
        LocalValue::Value(VariableValue::Secret(_))
    ));
    assert_eq!(app.value(&owner, &id).as_deref(), Some("geheim-1"));
    // The same row again, and a second value at the shared place.
    app.change(&owner, VariableEdit::Share { id: id.clone() });
    let new = VariableEdit::Value {
        id: id.clone(),
        value: "geheim-2".into(),
    };
    app.change(&owner, new);
    assert_eq!(app.value(&owner, &id).as_deref(), Some("geheim-2"));
    app.change(&owner, VariableEdit::Reset { id: id.clone() });
    assert_eq!(app.value(&owner, &id).as_deref(), Some("geheim-1"));

    // The mark can be set later, and covers both values.
    let open = app.add(&owner, "password", "offen-1", false);
    app.change(&owner, VariableEdit::Share { id: open.clone() });
    let edits = vec![
        VariableEdit::Value {
            id: open.clone(),
            value: "offen-2".into(),
        },
        VariableEdit::Secret {
            id: open.clone(),
            on: true,
        },
    ];
    let rows = app.store().change_variables(owner.clone(), edits);
    let row = rows.wait().unwrap().pop().unwrap();
    assert!(row.secret);
    assert!(matches!(row.shared, Some(VariableValue::Secret(_))));
    assert_eq!(app.value(&owner, &open).as_deref(), Some("offen-2"));
    app.quit();
    let dir = app.dir.path();
    for text in ["geheim-1", "geheim-2"] {
        assert_eq!(files_with(dir, text), Vec::<String>::new(), "{text}");
    }
    app.running = Some(start_unlocked(app.dir.path(), &app.keys));
    let row = app.change(
        &owner,
        VariableEdit::Secret {
            id: open.clone(),
            on: false,
        },
    );
    let row = row.unwrap();
    assert_eq!(row.shared, Some(text("offen-1")));
    assert_eq!(row.local, LocalValue::Value(text("offen-2")));
    // An empty value and one that only names another variable hide nothing.
    for harmless in ["", "{{other}}"] {
        let new = VariableEdit::Value {
            id: id.clone(),
            value: harmless.into(),
        };
        let row = app.change(&owner, new).unwrap();
        assert_eq!(row.value(), Some(&text(harmless)));
    }
}

#[test]
fn a_secret_that_cannot_be_opened_keeps_its_mark() {
    let mut app = App::new();
    let owner = app.environment("Staging");
    let id = app.add(&owner, "token", "geheim", true);
    app.quit();
    app.keys.set_mood(Mood::Refuses);
    let running = common::start(app.dir.path());
    running.store.unlock_secrets(app.keys.clone()).wait().ok();
    app.running = Some(running);
    let off = VariableEdit::Secret {
        id: id.clone(),
        on: false,
    };
    let answer = app.store().change_variables(owner.clone(), vec![off]);
    assert!(matches!(answer.wait(), Err(StoreError::Secret(_))));
    assert!(app.row(&owner, &id).secret);
    // A new value can be typed all the same, and is stored when the keychain answers.
    let new = VariableEdit::Value {
        id: id.clone(),
        value: "neues-geheimnis".into(),
    };
    app.change(&owner, new);
    assert_eq!(app.value(&owner, &id).as_deref(), Some("neues-geheimnis"));
    app.keys.set_mood(Mood::Works);
    app.store().unlock_secrets(app.keys.clone()).wait().unwrap();
    app.restart();
    assert_eq!(app.value(&owner, &id).as_deref(), Some("neues-geheimnis"));
}

#[test]
fn a_removed_variable_can_be_put_back_until_the_app_quits() {
    let mut app = App::new();
    let owner = app.environment("Staging");
    let names =
        |app: &App| -> Vec<String> { app.rows(&owner).into_iter().map(|row| row.key).collect() };
    let ids: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|key| app.add(&owner, key, "1", *key == "b"))
        .collect();
    let gone = app.change(&owner, VariableEdit::Remove { id: ids[1].clone() });
    assert_eq!(gone, None);
    assert_eq!(names(&app), ["a", "c"]);
    // Nothing else can change what is not there.
    let edit = VariableEdit::Key {
        id: ids[1].clone(),
        key: "x".into(),
    };
    let edits = vec![VariableEdit::Remove { id: ids[0].clone() }, edit];
    assert!(
        app.store()
            .change_variables(owner.clone(), edits)
            .wait()
            .is_err()
    );
    assert_eq!(names(&app), ["a", "c"], "all or none");
    let back = app.change(&owner, VariableEdit::PutBack { id: ids[1].clone() });
    assert_eq!(back.unwrap().key, "b");
    assert_eq!(names(&app), ["a", "b", "c"]);
    assert_eq!(app.value(&owner, &ids[1]).as_deref(), Some("1"));

    app.change(&owner, VariableEdit::Remove { id: ids[1].clone() });
    app.restart();
    app.store().session_restored().wait().unwrap();
    assert_eq!(count(app.store(), "SELECT count(*) FROM variable"), 2);
}

#[test]
fn another_table_can_not_be_reached() {
    let app = App::new();
    let (first, second) = (app.environment("First"), app.environment("Second"));
    let id = app.add(&first, "a", "1", false);
    for edit in [
        VariableEdit::Remove { id: id.clone() },
        VariableEdit::Reset { id: id.clone() },
        VariableEdit::PutBack { id: id.clone() },
    ] {
        let answer = app.store().change_variables(second.clone(), vec![edit]);
        assert!(matches!(answer.wait(), Err(StoreError::NotFound(_))));
    }
    assert_eq!(app.rows(&first).len(), 1);
}

#[test]
fn a_copy_has_secrets_of_its_own() {
    let mut app = App::new();
    let owner = app.environment("Staging");
    let id = app.add(&owner, "token", "geheim", true);
    app.change(&owner, VariableEdit::Share { id: id.clone() });
    let copy = app
        .store()
        .duplicate_environment(owner.id())
        .wait()
        .unwrap();
    let copy = VariableOwner::Environment(copy.id);
    let copied = app.rows(&copy).pop().unwrap();
    assert_ne!(copied.id, id);
    assert_ne!(copied.shared, app.row(&owner, &id).shared);
    app.change(&owner, VariableEdit::Remove { id });
    app.restart();
    assert_eq!(app.value(&copy, &copied.id).as_deref(), Some("geheim"));
}

/// FR-VAR-01: what a send gets, and what stops it.
#[test]
fn a_send_gets_the_tables_that_count() {
    let mut app = App::new();
    let store = app.store();
    let collection = store
        .create_collection(&*app.workspace, "Shop")
        .wait()
        .unwrap();
    let place = Place {
        parent: Parent::Collection(collection.id.clone()),
        position: Position::Last,
    };
    let request = store.create_request(place, "Orders").wait().unwrap();
    let tab = NewTab::new(&*app.workspace, TabKind::Request).showing(&*request.id, 1);
    let tab_id = tab.id.clone();
    store.open_tab(tab).wait().unwrap();

    let of_collection = VariableOwner::Collection(collection.id.clone());
    let (staging, globals) = (app.environment("Staging"), app.globals());
    app.add(&of_collection, "host", "collection.test", false);
    app.add(&globals, "host", "globals.test", false);
    let token = app.add(&staging, "token", "geheim", true);
    let gone = app.add(&staging, "gone", "x", false);
    let off = app.add(&staging, "off", "y", false);
    app.change(&staging, VariableEdit::Enabled { id: off, on: false });
    let unset = format!(
        "UPDATE variable SET local_state = 'unset', local_value = NULL WHERE id = '{gone}'"
    );
    store
        .wait(move |s| Ok(s.conn.execute(&unset, [])?))
        .unwrap();

    let table = |list: &[api_core::vars::Variable]| -> Vec<(String, String, bool, bool)> {
        list.iter()
            .map(|v| (v.key.clone(), v.value.clone(), v.enabled, v.locked))
            .collect()
    };
    let context = store.send_context(&*tab_id, "{}").wait().unwrap();
    assert_eq!(context.origin.environment_id, None);
    assert_eq!(table(&context.scopes.environment), []);
    let row = |key: &str, value: &str| (key.to_owned(), value.to_owned(), true, false);
    assert_eq!(
        table(&context.scopes.collection),
        [row("host", "collection.test")]
    );
    assert_eq!(
        table(&context.scopes.globals),
        [row("host", "globals.test")]
    );

    let choose = store.set_active_environment(&*app.workspace, Some(staging.id().into()));
    choose.wait().unwrap();
    let context = store.send_context(&*tab_id, "{}").wait().unwrap();
    assert_eq!(context.origin.environment_id.as_deref(), Some(staging.id()));
    let off = ("off".to_owned(), "y".to_owned(), false, false);
    assert_eq!(
        table(&context.scopes.environment),
        [row("token", "geheim"), off.clone()]
    );
    assert!(!format!("{context:?}").contains("geheim"));

    // The keychain says no: the send goes on until the value is needed.
    app.quit();
    app.keys.set_mood(Mood::Refuses);
    let running = common::start(app.dir.path());
    running.store.unlock_secrets(app.keys.clone()).wait().ok();
    app.running = Some(running);
    let context = app.store().send_context(&*tab_id, "{}").wait().unwrap();
    let locked = ("token".to_owned(), String::new(), true, true);
    assert_eq!(table(&context.scopes.environment), [locked, off]);
    // Restore after a script removed it.
    let row = app
        .change(&staging, VariableEdit::Reset { id: gone })
        .unwrap();
    assert_eq!((row.local.clone(), row.value()), (LocalValue::None, None));
    assert_eq!(app.row(&staging, &token).key, "token");
}

const EXAMPLE: &str = r#"{"name":"200 OK","originalRequest":{"method":"GET","url":"http://x.test","auth":{"type":"bearer","bearer":[{"key":"token","value":"geheim","type":"string"}]}},"status":"OK","code":200,"header":[],"cookie":[],"body":"{}"}"#;

#[test]
fn saved_responses_hang_below_their_request() {
    let mut app = App::new();
    let store = app.store();
    let collection = store
        .create_collection(&*app.workspace, "Shop")
        .wait()
        .unwrap();
    let place = Place {
        parent: Parent::Collection(collection.id.clone()),
        position: Position::Last,
    };
    let request = store.create_request(place, "Orders").wait().unwrap();
    let folder_place = Place {
        parent: Parent::Collection(collection.id.clone()),
        position: Position::Last,
    };
    let folder = store.create_folder(folder_place, "F").wait().unwrap();
    assert!(store.create_example(&*folder.id, EXAMPLE).wait().is_err());
    assert!(store.create_example(&*request.id, "[]").wait().is_err());

    let events = store.events();
    let row = store.create_example(&*request.id, EXAMPLE).wait().unwrap();
    assert_eq!((row.name.as_deref(), row.code), (Some("200 OK"), Some(200)));
    expect_event(&events, |event| {
        matches!(event, StoreEvent::TreeChanged { .. })
    });
    let example = store.load_example(&*row.id).wait().unwrap();
    assert_eq!((example.rev, example.deleted), (1, false));
    assert_eq!(
        (&example.node_id, &example.collection_id),
        (&request.id, &collection.id)
    );
    assert!(!example.doc.contains("geheim"));

    // Saved from a tab: like a request, with a conflict when somebody was faster.
    let tab = NewTab::new(&*app.workspace, TabKind::Example).showing(&*row.id, 1);
    let tab_id = tab.id.clone();
    store.open_tab(tab).wait().unwrap();
    let changed = example.doc.replace("\"code\":200", "\"code\":404");
    let save = |doc: &str, rev| store.save_example(&*row.id, doc, rev, Some(tab_id.clone()));
    assert_eq!(save(&changed, 1).wait().unwrap(), 2);
    assert!(matches!(
        save(&changed, 1).wait(),
        Err(StoreError::Conflict { current_rev: 2 })
    ));
    let item = ItemId::Example(row.id.clone());
    store.rename(item.clone(), "Not found").wait().unwrap();
    let copy = store.duplicate_example(&*row.id).wait().unwrap();
    assert_eq!(
        (copy.name.as_deref(), copy.code),
        (Some("Not found Copy"), Some(404))
    );
    let below = |app: &App| -> Vec<String> {
        let trees = app.store().sidebar(&*app.workspace).wait().unwrap();
        let examples = trees[0].examples.iter();
        examples.map(|line| line.name.clone().unwrap()).collect()
    };
    assert_eq!(below(&app), ["Not found", "Not found Copy"]);
    let tabs = store.tabs(&*app.workspace).wait().unwrap();
    let target = tabs[0].target.as_ref().unwrap();
    assert_eq!((target.name.as_deref(), target.rev), (Some("Not found"), 2));

    // Deleted and brought back, alone and with its request.
    let deleted = store.delete(item.clone()).wait().unwrap();
    assert_eq!(deleted.closed_tabs, std::slice::from_ref(&tab_id));
    assert_eq!(below(&app), ["Not found Copy"]);
    let restored = store.restore_last_deleted(&*app.workspace).wait().unwrap();
    assert_eq!(restored.unwrap().item, item);
    assert_eq!(below(&app), ["Not found", "Not found Copy"]);
    let node = ItemId::Node(request.id.clone());
    let deleted = store.delete(node.clone()).wait().unwrap();
    assert_eq!(deleted.closed_tabs, std::slice::from_ref(&tab_id));
    assert_eq!(below(&app), Vec::<String>::new());
    assert!(store.delete(item).wait().is_err());
    store.restore(node).wait().unwrap();
    app.restart();
    assert_eq!(below(&app), ["Not found", "Not found Copy"]);
    assert_eq!(files_with(app.dir.path(), "geheim"), Vec::<String>::new());
    app.quit();
    let conn = db::open(app.dir.path()).unwrap();
    assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
}
