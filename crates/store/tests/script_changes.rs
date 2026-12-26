#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! What scripts do to variables (data model section 6.3).

mod common;

use api_store::{
    ImportMode, ItemId, LocalValue, ScriptChange, ScriptValue, StoreEvent, VariableEdit,
    VariableOwner, VariableValue,
};
use common::app::{App, collection_file, collection_id, collection_text};
use common::{count, expect_event, files_with};

fn set(owner: &VariableOwner, key: &str, json: &str, secret: Option<bool>) -> ScriptChange {
    let value = json.to_owned();
    ScriptChange {
        owner: owner.clone(),
        key: key.into(),
        to: ScriptValue::Set { value, secret },
    }
}

fn unset(owner: &VariableOwner, key: &str) -> ScriptChange {
    ScriptChange {
        owner: owner.clone(),
        key: key.into(),
        to: ScriptValue::Unset,
    }
}

fn apply(app: &App, changes: Vec<ScriptChange>) {
    app.store().apply_script_changes(changes).wait().unwrap();
}

/// A collection whose variables have shared values.
fn imported(app: &App, rows: &str) -> VariableOwner {
    let text = collection_text("C", "", &format!(r#","variable":[{rows}]"#));
    let file = collection_file(&text);
    let imported = app
        .store()
        .import_collection(&*app.workspace, file, ImportMode::Add);
    VariableOwner::Collection(collection_id(imported.wait().unwrap().item))
}

#[test]
fn set_changes_the_last_enabled_row_and_only_its_local_value() {
    let app = App::new();
    let owner = imported(
        &app,
        r#"{"key":"a","value":"1"},{"key":"a","value":"2"},{"key":"a","value":"3","disabled":true},{"key":"b","value":"4"}"#,
    );
    let events = app.store().events();
    apply(&app, vec![set(&owner, "a", r#""new""#, None)]);
    expect_event(&events, |event| {
        *event
            == StoreEvent::VariablesChanged {
                owner: owner.clone(),
            }
    });
    assert_eq!(app.table(&owner), ["a=1", "a=new", "a=3", "b=4"]);
    let row = app.rows(&owner).remove(1);
    assert_eq!(row.shared, Some(VariableValue::Text("2".into())));
    assert!(!row.from_script);

    // The same value once more is no change, and nobody has to read the table again.
    apply(&app, vec![set(&owner, "a", r#""new""#, None)]);
    apply(&app, vec![set(&owner, "b", "5", None)]);
    let changes = events
        .wait_for(std::time::Duration::from_secs(5), |_| true)
        .unwrap();
    assert_eq!(changes, StoreEvent::VariablesChanged { owner });
    assert!(
        events
            .wait_for(std::time::Duration::from_millis(50), |_| true)
            .is_none()
    );
}

#[test]
fn set_adds_a_row_when_no_row_with_the_name_is_enabled() {
    let app = App::new();
    let owner = imported(&app, r#"{"key":"off","value":"1","disabled":true}"#);
    let globals = app.globals();
    apply(
        &app,
        vec![
            set(&owner, "off", r#""2""#, None),
            set(&owner, "new", r#""3""#, Some(false)),
            set(&globals, "token", r#""sekret""#, Some(true)),
            set(&owner, "new", r#""4""#, None),
        ],
    );
    assert_eq!(app.table(&owner), ["off=1", "off=2", "new=4"]);
    assert_eq!(app.table(&globals), ["token*=sekret"]);
    let row = app.row(&owner, "new");
    assert!(row.from_script && row.shared.is_none());
    assert_eq!(files_with(app.dir.path(), "sekret"), Vec::<String>::new());
}

#[test]
fn the_type_of_a_value_survives() {
    let app = App::new();
    let owner = app.globals();
    let values = [
        ("number", "12.50", "12.50"),
        ("object", r#"{"b":[1,null],"a":"x"}"#, "[object Object]"),
        ("text", r#""say \"hi\" \n""#, "say \"hi\" \n"),
        ("flag", "true", "true"),
        ("nothing", "null", "null"),
    ];
    for secret in [false, true] {
        let changes = values.map(|(key, json, _)| set(&owner, key, json, Some(secret)));
        apply(&app, changes.to_vec());
        for (key, json, text) in values {
            let row = app.row(&owner, key);
            assert_eq!(row.secret, secret);
            assert_eq!(
                app.open(row.value().unwrap()),
                if secret && key == "object" {
                    json
                } else {
                    text
                }
            );
        }
    }
    // A caller that forgets the quotes: nothing is stored.
    let wrong = vec![
        set(&owner, "flag", "1", None),
        set(&owner, "text", "say", None),
    ];
    assert!(app.store().apply_script_changes(wrong).wait().is_err());
    assert_eq!(app.open(app.row(&owner, "flag").value().unwrap()), "true");
}

#[test]
fn unset_marks_every_enabled_row_and_deletes_what_a_script_made() {
    let app = App::new();
    let owner = imported(
        &app,
        r#"{"key":"a","value":"1"},{"key":"a","value":"2"},{"key":"a","value":"3","disabled":true}"#,
    );
    let mine = app.add(&owner, "typed", "local only", false);
    apply(
        &app,
        vec![
            set(&owner, "made", r#""x""#, None),
            set(&owner, "shared later", r#""y""#, None),
        ],
    );
    let id = app.row(&owner, "shared later").id;
    app.change(&owner, VariableEdit::Share { id });
    let names = ["a", "typed", "made", "shared later", "not there"];
    apply(&app, names.map(|name| unset(&owner, name)).to_vec());
    assert_eq!(
        app.table(&owner),
        [
            "a=(none)",
            "a=(none)",
            "a=3",
            "typed=(none)",
            "shared later=(none)"
        ]
    );
    assert_eq!(app.row(&owner, "typed").local, LocalValue::Unset);
    // The user can take it back, and a script can set it again.
    app.change(
        &owner,
        VariableEdit::Reset {
            id: app.rows(&owner)[0].id.clone(),
        },
    );
    apply(&app, vec![set(&owner, "typed", r#""again""#, None)]);
    assert_eq!(app.table(&owner)[0], "a=1");
    let row = app.row(&owner, "typed");
    assert_eq!((row.id, row.from_script), (mine, false));
    // In one send, in this order.
    apply(
        &app,
        vec![
            set(&owner, "made", "1", None),
            unset(&owner, "made"),
            unset(&owner, "a"),
            set(&owner, "a", r#""last""#, None),
        ],
    );
    assert_eq!(app.table(&owner)[..2], ["a=(none)", "a=last"]);
    assert_eq!(app.rows(&owner).len(), 5);
}

#[test]
fn a_script_can_make_a_variable_secret_but_not_open_it() {
    let app = App::new();
    let owner = imported(&app, r#"{"key":"token","value":"sekret-shared"}"#);
    app.set(&owner, "token", "sekret-typed");
    assert!(!files_with(app.dir.path(), "sekret-shared").is_empty());
    apply(
        &app,
        vec![set(&owner, "token", r#""sekret-set""#, Some(true))],
    );
    let row = app.row(&owner, "token");
    assert!(row.secret);
    assert_eq!(app.open(row.value().unwrap()), "sekret-set");
    assert_eq!(app.open(&row.shared.unwrap()), "sekret-shared");
    assert_eq!(files_with(app.dir.path(), "sekret"), Vec::<String>::new());
    let secrets = count(app.store(), "SELECT count(*) FROM secret");
    assert_eq!(secrets, 2, "the value that was replaced got no row");

    apply(
        &app,
        vec![set(&owner, "token", r#""sekret-next""#, Some(false))],
    );
    let row = app.row(&owner, "token");
    assert!(row.secret, "that is for the user to decide");
    assert_eq!(app.open(row.value().unwrap()), "sekret-next");
    assert_eq!(files_with(app.dir.path(), "sekret"), Vec::<String>::new());
}

#[test]
fn a_secret_of_a_script_waits_for_the_keychain_in_memory() {
    let mut app = App::locked();
    let globals = app.globals();
    app.add(&globals, "plain", "sekret-typed", false);
    apply(
        &app,
        vec![
            set(&globals, "new", r#""sekret-new""#, Some(true)),
            set(&globals, "plain", r#""sekret-now""#, Some(true)),
        ],
    );
    assert_eq!(
        app.table(&globals),
        ["plain*=sekret-now", "new*=sekret-new"]
    );
    assert_eq!(files_with(app.dir.path(), "sekret"), Vec::<String>::new());
    assert!(app.store().secrets_status().wait().unwrap().only_in_memory);
    app.unlock();
    app.restart();
    assert_eq!(
        app.table(&globals),
        ["plain*=sekret-now", "new*=sekret-new"]
    );
}

#[test]
fn changes_are_all_or_none_and_a_table_that_is_gone_is_skipped() {
    let app = App::new();
    let globals = app.globals();
    app.run(
        "CREATE TRIGGER fail BEFORE INSERT ON variable WHEN new.key = 'bad'
         BEGIN SELECT RAISE(ABORT, 'no'); END",
    );
    let changes = vec![
        set(&globals, "good", "1", None),
        set(&globals, "bad", r#""sekret""#, Some(true)),
    ];
    assert!(app.store().apply_script_changes(changes).wait().is_err());
    assert_eq!(app.rows(&globals), []);
    assert_eq!(count(app.store(), "SELECT count(*) FROM secret"), 0);

    // The user deleted the environment while the request was under way.
    let id = app.environment("E");
    let deleted = VariableOwner::Environment(id.clone());
    app.store()
        .delete(ItemId::Environment(id.clone()))
        .wait()
        .unwrap();
    let gone = VariableOwner::Collection("gone".into());
    let events = app.store().events();
    apply(
        &app,
        vec![
            set(&gone, "a", "1", None),
            set(&deleted, "a", "2", None),
            unset(&gone, "a"),
            set(&globals, "a", "3", None),
        ],
    );
    let event = expect_event(&events, |event| {
        matches!(event, StoreEvent::VariablesChanged { .. })
    });
    assert_eq!(event, StoreEvent::VariablesChanged { owner: globals });
    app.store().restore(ItemId::Environment(id)).wait().unwrap();
    assert_eq!(app.table(&deleted), ["a=2"]);
}

#[test]
fn debug_output_holds_no_value() {
    let owner = VariableOwner::Collection("c".into());
    let shown = format!(
        "{:?} {:?}",
        set(&owner, "a", "sekret", None),
        unset(&owner, "b")
    );
    assert!(
        shown.contains("Set") && !shown.contains("sekret"),
        "{shown}"
    );
}
