#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Which scripts may run, and what the Trust dialog lists (architecture section 7.4).

mod common;

use api_store::{
    ItemId, Parent, Place, Position, ScriptList, ScriptWhen, StoreError, StoreEvent, Trust,
    collection,
};
use common::app::{App, collection_file, collection_text};
use common::{count, expect_event, node_id};

fn script(name: &str) -> String {
    format!(r#""event":[{{"listen":"test","script":{{"exec":["{name}"]}}}}]"#)
}

/// root script; A (script) > B > r1 (script), r2; C > r3 (an empty script); r4 (script).
fn tree() -> String {
    let empty = r#""event":[{"listen":"test","script":{"exec":["", " "]}}, {"listen":"test","disabled":true,"script":"x"}]"#;
    let items = format!(
        r#"{{"name":"A",{},"item":[{{"name":"B","item":[
               {{"name":"r1",{},"request":"https://x","response":[{{"name":"example"}}]}},
               {{"name":"r2","request":"https://x"}}]}}]}},
           {{"name":"C","item":[{{"name":"r3",{empty},"request":"https://x"}}]}},
           {{"event":[{{"listen":"prerequest","script":["one","two"]}},{{"listen":"test","script":"four"}}],"request":"https://nameless"}}"#,
        script("in A"),
        script("in r1"),
    );
    collection_text("Root", &items, &format!(",{}", script("in root")))
}

struct Tree {
    app: App,
    collection: String,
}

impl Tree {
    fn new() -> Self {
        let app = App::new();
        let mode = api_store::ImportMode::Add;
        let file = collection_file(&tree());
        let imported = app.store().import_collection(&*app.workspace, file, mode);
        let collection = common::app::collection_id(imported.wait().unwrap().item);
        Self { app, collection }
    }

    fn root(&self) -> ItemId {
        ItemId::Collection(self.collection.clone())
    }

    fn node(&self, name: &str) -> ItemId {
        let name = name.to_owned();
        let id = self.app.store().wait(move |s| Ok(node_id(&s.conn, &name)));
        ItemId::Node(id.unwrap())
    }

    fn list(&self, item: &ItemId) -> ScriptList {
        self.app.store().scripts_of(item.clone()).wait().unwrap()
    }

    fn trust(&self, item: &ItemId) {
        self.app.store().trust_scripts(item.clone()).wait().unwrap();
    }

    fn mark(&self, name: &str) {
        let id = self.node(name).id().to_owned();
        self.app
            .store()
            .wait(move |s| {
                let sql = "UPDATE node SET script_trust = 'untrusted' WHERE id = ?1";
                Ok(s.conn.execute(sql, [id])?)
            })
            .unwrap();
    }

    fn may_run(&self, name: &str) -> bool {
        let id = self.node(name).id().to_owned();
        let trust = self
            .app
            .store()
            .wait(move |s| collection::effective_trust(&s.conn, &id));
        trust.unwrap() == Trust::Trusted
    }

    /// `untrusted` and `has_scripts` of the collection and of its items.
    fn shields(&self) -> Vec<String> {
        let trees = self.app.store().sidebar(&*self.app.workspace);
        let tree = trees.wait().unwrap().remove(0);
        let shield = |untrusted, scripts| match (untrusted, scripts) {
            (true, true) => "shield",
            (true, false) => "mark",
            (false, true) => "scripts",
            (false, false) => "-",
        };
        let top = tree.collection;
        let mut lines = vec![format!(
            "{} {}",
            top.name,
            shield(top.untrusted, top.has_scripts)
        )];
        let mut nodes: Vec<String> = tree
            .nodes
            .iter()
            .map(|row| {
                let name = row.name.as_deref().unwrap_or("?");
                format!("{name} {}", shield(row.untrusted, row.has_scripts))
            })
            .collect();
        nodes.sort();
        lines.append(&mut nodes);
        lines
    }
}

fn paths(list: &ScriptList) -> Vec<String> {
    let line = |script: &api_store::StoredScript| {
        let when = match script.when {
            ScriptWhen::PreRequest => "pre",
            ScriptWhen::PostResponse => "post",
        };
        let text = script.text.as_str().replace('\n', "|");
        format!("{} {when} {text}", script.path.join("/"))
    };
    list.scripts.iter().map(line).collect()
}

#[test]
fn an_imported_collection_is_reviewed_as_a_whole() {
    let tree = Tree::new();
    assert_eq!(
        tree.shields(),
        [
            "Root shield",
            "? scripts",
            "A scripts",
            "B scripts",
            "C -",
            "r1 scripts",
            "r2 -",
            "r3 -"
        ]
    );
    let all = [
        "Root post in root",
        "Root/A post in A",
        "Root/A/B/r1 post in r1",
        "Root/https://nameless pre one|two",
        "Root/https://nameless post four",
    ];
    for item in [
        tree.root(),
        tree.node("A"),
        tree.node("r2"),
        tree.node("r3"),
    ] {
        let list = tree.list(&item);
        assert_eq!((list.root, &*list.root_name), (tree.root(), "Root"));
        assert!(!list.trusted);
        assert_eq!(paths(&tree.list(&item)), all);
    }
    let example = tree.app.store().wait(|s| {
        let id = "SELECT id FROM example";
        Ok(s.conn.query_row(id, [], |row| row.get::<_, String>(0))?)
    });
    let list = tree.list(&ItemId::Example(example.unwrap()));
    assert_eq!(list.root, tree.root());

    let events = tree.app.store().events();
    tree.trust(&tree.root());
    expect_event(&events, |event| {
        matches!(event, StoreEvent::CollectionsChanged { .. })
    });
    expect_event(&events, |event| {
        *event
            == StoreEvent::TreeChanged {
                collection_id: tree.collection.clone(),
            }
    });
    // Now each item stands for itself.
    let list = tree.list(&tree.node("A"));
    assert!(list.trusted);
    assert_eq!((&list.root, &*list.root_name), (&tree.node("A"), "A"));
    assert_eq!(paths(&list), ["A post in A", "A/B/r1 post in r1"]);
    assert_eq!(paths(&tree.list(&tree.node("r2"))), Vec::<String>::new());
    assert_eq!(tree.list(&tree.root()).scripts.len(), 5);

    let store = tree.app.store();
    store.distrust_scripts(&*tree.collection).wait().unwrap();
    expect_event(&events, |event| {
        matches!(event, StoreEvent::CollectionsChanged { .. })
    });
    assert!(!tree.may_run("r1"));
    assert!(!tree.list(&tree.root()).trusted);
}

#[test]
fn a_mark_on_a_folder_is_about_everything_in_it() {
    let tree = Tree::new();
    tree.trust(&tree.root());
    tree.mark("A");
    tree.mark("B");
    tree.mark("r1");
    tree.mark("C");
    assert_eq!(
        tree.shields(),
        [
            "Root scripts",
            "? scripts",
            "A shield",
            "B shield",
            "C mark",
            "r1 shield",
            "r2 -",
            "r3 -"
        ]
    );
    // The topmost one with a mark, not the nearest.
    let list = tree.list(&tree.node("r2"));
    assert_eq!((&list.root, &*list.root_name), (&tree.node("A"), "A"));
    assert!(!list.trusted);
    assert_eq!(paths(&list), ["A post in A", "A/B/r1 post in r1"]);
    let list = tree.list(&tree.root());
    assert!(
        list.trusted,
        "a mark inside says nothing about the collection"
    );

    // Trusting an item below does not overrule what is above it.
    tree.trust(&tree.node("B"));
    assert!(!tree.may_run("r1") && !tree.may_run("r2"));
    assert_eq!(
        tree.shields()[2..6],
        ["A shield", "B scripts", "C mark", "r1 scripts"]
    );
    tree.trust(&tree.node("A"));
    assert!(tree.may_run("r1") && tree.may_run("r2"));
    assert!(!tree.may_run("r3"), "C was not part of it");
}

#[test]
fn what_was_in_the_trash_was_not_reviewed() {
    let tree = Tree::new();
    let store = tree.app.store();
    let deleted = tree.node("r1");
    store.delete(deleted.clone()).wait().unwrap();
    assert_eq!(
        tree.shields(),
        [
            "Root shield",
            "? scripts",
            "A scripts",
            "B -",
            "C -",
            "r2 -",
            "r3 -"
        ]
    );
    assert_eq!(tree.list(&tree.root()).scripts.len(), 4);
    let result = store.scripts_of(deleted.clone()).wait();
    assert!(matches!(result, Err(StoreError::NotFound(_))));
    let result = store.trust_scripts(deleted.clone()).wait();
    assert!(matches!(result, Err(StoreError::NotFound(_))));

    tree.trust(&tree.root());
    store.restore(deleted.clone()).wait().unwrap();
    assert!(!tree.may_run("r1"), "nobody has seen its script");
    assert!(tree.may_run("r2"));
    let list = tree.list(&deleted);
    assert_eq!(list.root, deleted);
    tree.trust(&deleted);
    assert!(tree.may_run("r1"));

    // An item that was trusted when it was deleted stays trusted.
    store.delete(deleted.clone()).wait().unwrap();
    tree.trust(&tree.root());
    store.restore(deleted).wait().unwrap();
    assert!(tree.may_run("r1"));
}

#[test]
fn scripts_of_deleted_items_do_not_count_for_the_collection() {
    let tree = Tree::new();
    let store = tree.app.store();
    let doc = r#"{"info":{"name":"Root"},"item":[]}"#;
    store
        .save_collection(&*tree.collection, doc, 1, None)
        .wait()
        .unwrap();
    store.delete(tree.node("A")).wait().unwrap();
    assert_eq!(
        tree.shields()[0],
        "Root shield",
        "the nameless request has one"
    );
    let nameless = "SELECT count(*) FROM node WHERE name IS NULL";
    assert_eq!(count(store, nameless), 1);
    let id = store.wait(|s| {
        let id = "SELECT id FROM node WHERE name IS NULL";
        Ok(s.conn.query_row(id, [], |row| row.get::<_, String>(0))?)
    });
    store.delete(ItemId::Node(id.unwrap())).wait().unwrap();
    assert_eq!(
        tree.shields(),
        [
            "Root mark",
            "B scripts",
            "C -",
            "r1 scripts",
            "r2 -",
            "r3 -"
        ]
    );
}

#[test]
fn new_rows_know_whether_they_have_scripts() {
    let tree = Tree::new();
    let store = tree.app.store();
    let place = || Place {
        parent: Parent::Collection(tree.collection.clone()),
        position: Position::Last,
    };
    let empty = store.create_request(place(), "empty").wait().unwrap();
    assert!(!empty.has_scripts);
    let copy = store.duplicate_node(tree.node("r1").id()).wait().unwrap();
    assert!(copy.has_scripts && copy.untrusted);
    let copy = store.duplicate_node(tree.node("B").id()).wait().unwrap();
    assert!(copy.has_scripts, "a folder has those of its requests");
    let copy = store.duplicate_node(tree.node("C").id()).wait().unwrap();
    assert!(!copy.has_scripts);
    let copy = store
        .duplicate_collection(&*tree.collection)
        .wait()
        .unwrap();
    assert!(copy.has_scripts && copy.untrusted);
    let new = store.create_collection(&*tree.app.workspace, "new").wait();
    assert!(!new.unwrap().has_scripts);
}

#[test]
fn only_items_with_scripts_can_be_asked_for() {
    let tree = Tree::new();
    let store = tree.app.store();
    let environment = ItemId::Environment(tree.app.environment("E"));
    for item in [
        environment,
        ItemId::Collection("nothing".into()),
        ItemId::Node("nothing".into()),
        ItemId::Example("nothing".into()),
    ] {
        assert!(store.scripts_of(item.clone()).wait().is_err(), "{item:?}");
        assert!(store.trust_scripts(item).wait().is_err());
    }
    assert!(store.distrust_scripts("nothing").wait().is_err());
    let shown = format!("{:?}", tree.list(&tree.root()));
    assert!(
        !shown.contains("in r1") && !shown.contains("nameless"),
        "{shown}"
    );
}
