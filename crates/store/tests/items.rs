#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Collections, folders and requests as the UI works with them: through the handle only.

mod common;

use std::time::{Duration, Instant};

use api_core::error::AppError;
use api_core::json::{parse, to_string};
use api_core::model::{Collection, Item};
use api_store::{
    Draft, ItemId, NewTab, Parent, Place, Position, RestoredTo, Step, StoreError, StoreEvent,
    StoreHandle, TabKind, Trust, collection, db,
};
use common::{expect_event, tab_ids};

/// The visible tree of a collection as paths of names, in the order of the sidebar.
fn outline(store: &StoreHandle, collection_id: &str) -> Vec<String> {
    let rows = store.collection_tree(collection_id).wait().unwrap();
    // Lines whose folder is deleted have no visible parent and are not reached from the top.
    let children = |parent: Option<&str>| {
        let rows = rows
            .iter()
            .filter(move |row| row.parent_id.as_deref() == parent);
        rows.collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    let mut open: Vec<(String, &api_store::TreeRow)> = Vec::new();
    for row in children(None).into_iter().rev() {
        open.push((row.name.clone().unwrap_or_default(), row));
    }
    while let Some((path, row)) = open.pop() {
        for child in children(Some(&row.id)).into_iter().rev() {
            let name = child.name.as_deref().unwrap_or_default();
            open.push((format!("{path}/{name}"), child));
        }
        out.push(path);
    }
    out
}

fn export(store: &StoreHandle, collection_id: &str) -> String {
    let id = collection_id.to_owned();
    store
        .wait(move |s| Ok(to_string(&common::export_plain(&s.conn, &id))))
        .unwrap()
}

fn at(parent: Parent, position: Position) -> Place {
    Place { parent, position }
}

fn request_tab(store: &StoreHandle, workspace: &str, id: &str, target: Option<(&str, i64)>) {
    let mut tab = NewTab {
        id: id.to_owned(),
        ..NewTab::new(workspace, TabKind::Request)
    };
    if let Some((target, rev)) = target {
        tab = tab.showing(target, rev);
    }
    store.open_tab(tab).wait().unwrap();
}

fn draft(tab: &str, doc: &str) -> Draft {
    Draft {
        tab_id: tab.to_owned(),
        doc: doc.to_owned(),
        trust: Trust::Trusted,
    }
}

fn integrity(dir: &tempfile::TempDir) {
    let conn = db::open(dir.path()).unwrap();
    assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
}

/// FR-COL-01 and data model section 8: what the app creates is what the Postman SDK would
/// have written.
#[test]
fn new_items_are_exported_like_the_sdk_writes_them() {
    let (dir, store, workspace) = common::store();
    let events = store.events();
    let c = store
        .create_collection(&*workspace, "New Collection")
        .wait()
        .unwrap();
    let folder = store
        .create_folder(Place::in_collection(&*c.id), "New Folder")
        .wait()
        .unwrap();
    let inner = store
        .create_request(Place::in_folder(&*folder.id), "New Request")
        .wait()
        .unwrap();
    let second = store
        .create_request(Place::in_collection(&*c.id), "New Request")
        .wait()
        .unwrap();

    let sdk =
        std::fs::read_to_string(common::crate_dir().join("../core/src/model/fixtures/sdk.json"))
            .unwrap();
    let expected = to_string(parse(&sdk).unwrap().get("nested").unwrap());
    let exported = export(&store, &c.id)
        .replace(&c.id, "collection-id")
        .replace(&folder.id, "folder-id")
        .replace(&inner.id, "request-id")
        .replace(&second.id, "request-2-id");
    assert_eq!(exported, expected);

    // The sidebar shows them without reading a document.
    let sidebar = store.sidebar(&*workspace).wait().unwrap();
    assert_eq!(sidebar.len(), 1);
    assert_eq!(
        (
            sidebar[0].collection.name.as_str(),
            sidebar[0].collection.untrusted
        ),
        ("New Collection", false)
    );
    assert_eq!(
        outline(&store, &c.id),
        ["New Folder", "New Folder/New Request", "New Request"]
    );
    assert!(folder.is_folder && !inner.is_folder);
    assert_eq!(inner.parent_id.as_deref(), Some(folder.id.as_str()));
    assert_eq!(
        (inner.method.as_deref(), inner.url.as_deref()),
        (Some("GET"), Some(""))
    );
    assert_eq!(
        (folder.method.as_deref(), folder.url.as_deref()),
        (None, None)
    );

    // The UI heard about every step.
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::CollectionsChanged {
            workspace_id: workspace.clone()
        })
    );
    for _ in 0..3 {
        assert_eq!(
            events.try_next(),
            Some(StoreEvent::TreeChanged {
                collection_id: c.id.clone()
            })
        );
    }
    assert_eq!(events.try_next(), None);

    // Nothing can be put into what is not there, or into a request.
    for place in [Place::in_collection("gone"), Place::in_folder("gone")] {
        assert!(matches!(
            store.create_request(place, "x").wait(),
            Err(StoreError::NotFound(_))
        ));
    }
    assert!(matches!(
        store
            .create_folder(Place::in_folder(&*inner.id), "x")
            .wait(),
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        store.create_collection("no such workspace", "x").wait(),
        Err(StoreError::NotFound("workspace"))
    ));
    drop(store);
    integrity(&dir);
}

#[test]
fn items_go_where_they_are_put() {
    let (dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let top = || Parent::Collection(c.id.clone());
    let new = |position, name: &str| {
        store
            .create_request(at(top(), position), name)
            .wait()
            .unwrap()
    };
    let a = new(Position::Last, "a");
    let b = new(Position::Last, "b");
    let first = new(Position::First, "first");
    new(Position::After(a.id.clone()), "mid");
    let folder = store
        .create_folder(at(top(), Position::Before(b.id.clone())), "before b")
        .wait()
        .unwrap();
    assert_eq!(
        outline(&store, &c.id),
        ["first", "a", "mid", "before b", "b"]
    );

    // "Move up" and "Move down".
    assert!(store.step_node(&*b.id, Step::Up).wait().unwrap());
    assert_eq!(
        outline(&store, &c.id),
        ["first", "a", "mid", "b", "before b"]
    );
    assert!(!store.step_node(&*first.id, Step::Up).wait().unwrap());
    assert!(!store.step_node(&*folder.id, Step::Down).wait().unwrap());
    assert!(store.step_node(&*first.id, Step::Down).wait().unwrap());
    assert_eq!(
        outline(&store, &c.id),
        ["a", "first", "mid", "b", "before b"]
    );

    // Always the same gap: the keys run out of room and the siblings are numbered again.
    let mut expected = vec!["a".to_owned()];
    for n in 0..70 {
        new(Position::After(a.id.clone()), &format!("n{n}"));
        expected.insert(1, format!("n{n}"));
    }
    expected.extend(["first", "mid", "b", "before b"].map(str::to_owned));
    assert_eq!(outline(&store, &c.id), expected);
    let keys: Vec<f64> = store
        .wait(|s| {
            Ok(s.conn
                .prepare("SELECT sort_key FROM node ORDER BY sort_key, pk")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?)
        })
        .unwrap();
    assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{keys:?}");

    // A neighbour that is somewhere else is no place.
    let elsewhere = store
        .create_request(Place::in_folder(&*folder.id), "inside")
        .wait()
        .unwrap();
    assert!(matches!(
        store
            .create_request(at(top(), Position::After(elsewhere.id)), "x")
            .wait(),
        Err(StoreError::NotFound("neighbour"))
    ));
    drop(store);
    integrity(&dir);
}

#[test]
fn collections_keep_their_order() {
    let (_dir, store, workspace) = common::store();
    let names = || -> Vec<String> {
        let sidebar = store.sidebar(&*workspace).wait().unwrap();
        sidebar
            .into_iter()
            .map(|tree| tree.collection.name)
            .collect()
    };
    let [a, b, c] =
        ["A", "B", "C"].map(|name| store.create_collection(&*workspace, name).wait().unwrap());
    assert_eq!(names(), ["A", "B", "C"]);
    let events = store.events();
    store
        .move_collection(&*c.id, Position::First)
        .wait()
        .unwrap();
    assert_eq!(names(), ["C", "A", "B"]);
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::CollectionsChanged {
            workspace_id: workspace.clone()
        })
    );
    assert!(store.step_collection(&*a.id, Step::Down).wait().unwrap());
    assert_eq!(names(), ["C", "B", "A"]);
    assert!(!store.step_collection(&*a.id, Step::Down).wait().unwrap());
    assert!(!store.step_collection(&*c.id, Step::Up).wait().unwrap());
    store
        .move_collection(&*a.id, Position::Before(b.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(names(), ["C", "A", "B"]);

    // A deleted collection is not a neighbour and not in the list; Undo puts it back in
    // its old place.
    store
        .delete(ItemId::Collection(a.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(names(), ["C", "B"]);
    assert!(matches!(
        store
            .move_collection(&*b.id, Position::After(a.id.clone()))
            .wait(),
        Err(StoreError::NotFound(_))
    ));
    store
        .restore(ItemId::Collection(a.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(names(), ["C", "A", "B"]);
}

/// Data model section 3, "Rev": a new name is saved at once, is no new revision, and
/// reaches the drafts of open tabs.
#[test]
fn rename_is_saved_at_once_and_reaches_open_drafts() {
    let (dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "Shop").wait().unwrap();
    let r = store
        .create_request(Place::in_collection(&*c.id), "Old name")
        .wait()
        .unwrap();
    // Content with fields this version does not know.
    let loaded = store.load_node(&*r.id).wait().unwrap();
    let odd = loaded.doc.replacen('{', r#"{"x":1E5,"#, 1);
    assert_eq!(store.save_node(&*r.id, &*odd, 1, None).wait().unwrap(), 2);

    // One tab whose draft is on disk, one whose draft was typed a moment ago.
    let unsaved = odd.replace(r#""method":"GET""#, r#""method":"POST""#);
    request_tab(&store, &workspace, "stored", Some((&r.id, 2)));
    request_tab(&store, &workspace, "typed", Some((&r.id, 2)));
    store
        .put_draft(draft("stored", &unsaved), Instant::now())
        .unwrap();
    store.flush(Duration::from_secs(2)).unwrap();
    store
        .put_draft(draft("typed", &unsaved), Instant::now())
        .unwrap();

    let events = store.events();
    store
        .rename(ItemId::Node(r.id.clone()), "New name")
        .wait()
        .unwrap();
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::TreeChanged {
            collection_id: c.id.clone()
        })
    );
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::Renamed {
            item: ItemId::Node(r.id.clone()),
            name: "New name".into()
        })
    );

    let renamed = store.load_node(&*r.id).wait().unwrap();
    assert_eq!(renamed.rev, 2, "a new name is not a new revision");
    assert_eq!(renamed.doc, odd.replace("Old name", "New name"));
    assert_eq!(outline(&store, &c.id), ["New name"]);
    let hits = |text: &str| store.search(&*workspace, text, 10).wait().unwrap().len();
    assert_eq!((hits("old"), hits("new na")), (0, 1));

    let expected = unsaved.replace("Old name", "New name");
    for tab in store.tabs(&*workspace).wait().unwrap() {
        assert_eq!(tab.draft.unwrap().doc, expected, "{}", tab.id);
        assert_eq!(tab.target.unwrap().name.as_deref(), Some("New name"));
    }
    // What was still waiting is written with the new name, not with the old one.
    store.flush(Duration::from_secs(2)).unwrap();
    let on_disk = store
        .wait(|s| api_store::drafts::load(&s.conn, "typed"))
        .unwrap()
        .unwrap();
    assert_eq!(on_disk.doc, expected);
    // Saving such a tab keeps the name.
    assert_eq!(
        store
            .save_node(&*r.id, &*expected, 2, Some("typed".into()))
            .wait()
            .unwrap(),
        3
    );
    assert_eq!(outline(&store, &c.id), ["New name"]);

    // The collection.
    let tab = NewTab {
        id: "collection tab".into(),
        ..NewTab::new(&*workspace, TabKind::Collection).showing(&*c.id, 1)
    };
    store.open_tab(tab).wait().unwrap();
    let root = store.load_collection(&*c.id).wait().unwrap();
    let mut edited = Collection::parse(&root.doc).unwrap();
    edited.set_description(Some("about the shop"));
    store
        .put_draft(draft("collection tab", &edited.to_json()), Instant::now())
        .unwrap();
    store
        .rename(ItemId::Collection(c.id.clone()), "Store")
        .wait()
        .unwrap();
    let root = store.load_collection(&*c.id).wait().unwrap();
    assert_eq!((root.name.as_str(), root.rev), ("Store", 1));
    assert_eq!(
        Collection::parse(&root.doc).unwrap().name().as_deref(),
        Some("Store")
    );
    assert_eq!(
        store.sidebar(&*workspace).wait().unwrap()[0]
            .collection
            .name,
        "Store"
    );
    let tabs = store.tabs(&*workspace).wait().unwrap();
    let draft_now = Collection::parse(&tabs[2].draft.as_ref().unwrap().doc).unwrap();
    assert_eq!(draft_now.name().as_deref(), Some("Store"));
    assert_eq!(draft_now.description().as_deref(), Some("about the shop"));

    // Not for what is in the trash, or gone.
    store.delete(ItemId::Node(r.id.clone())).wait().unwrap();
    for item in [
        ItemId::Node(r.id.clone()),
        ItemId::Collection("gone".into()),
    ] {
        assert!(matches!(
            store.rename(item, "x").wait(),
            Err(StoreError::NotFound(_))
        ));
    }
    drop(store);
    integrity(&dir);
}

#[test]
fn saving_checks_the_revision() {
    let (dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let r = store
        .create_request(Place::in_collection(&*c.id), "Login")
        .wait()
        .unwrap();
    let loaded = store.load_node(&*r.id).wait().unwrap();
    assert_eq!(
        (loaded.rev, loaded.trust, loaded.deleted),
        (1, Trust::Trusted, false)
    );
    assert_eq!(loaded.collection_id, c.id);

    // Two tabs load the same request.
    request_tab(&store, &workspace, "one", Some((&r.id, loaded.rev)));
    request_tab(&store, &workspace, "two", Some((&r.id, loaded.rev)));
    let mut first = Item::parse(&loaded.doc).unwrap();
    first.set_method("POST").unwrap();
    first
        .set_url("https://auth.example.com/login?next=/")
        .unwrap();
    let mut second = Item::parse(&loaded.doc).unwrap();
    second.set_url("https://other.example.com").unwrap();
    store
        .put_draft(draft("one", &first.to_json()), Instant::now())
        .unwrap();
    store
        .put_draft(draft("two", &second.to_json()), Instant::now())
        .unwrap();

    let events = store.events();
    let rev = store
        .save_node(&*r.id, first.to_json(), 1, Some("one".into()))
        .wait()
        .unwrap();
    assert_eq!(rev, 2);
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::TreeChanged {
            collection_id: c.id.clone()
        })
    );
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::Saved {
            item: ItemId::Node(r.id.clone()),
            rev: 2
        })
    );
    let row = &store.collection_tree(&*c.id).wait().unwrap()[0];
    assert_eq!(row.method.as_deref(), Some("POST"));
    assert_eq!(
        row.url.as_deref(),
        Some("https://auth.example.com/login?next=/")
    );
    assert_eq!(
        store
            .search(&*workspace, "auth.example", 5)
            .wait()
            .unwrap()
            .len(),
        1
    );

    // The saved tab is clean and based on the new revision. Its draft does not come back,
    // although it was still waiting to be written when the save came.
    store.flush(Duration::from_secs(2)).unwrap();
    let tabs = store.tabs(&*workspace).wait().unwrap();
    assert_eq!((tabs[0].base_rev, &tabs[0].draft), (Some(2), &None));
    assert_eq!(tabs[1].base_rev, Some(1));
    assert_eq!(
        tabs[1].target.as_ref().unwrap().rev,
        2,
        "the other tab can see the conflict"
    );

    // The second tab saves what it loaded at revision 1: refused, and nothing changes.
    let error = store
        .save_node(&*r.id, second.to_json(), 1, Some("two".into()))
        .wait()
        .unwrap_err();
    assert_eq!(error.conflict_rev(), Some(2));
    let shown = AppError::from(&error);
    assert_eq!(shown.code.as_str(), "store.conflict");
    assert_eq!(shown.message, "The item was changed in another tab");
    assert_eq!(store.load_node(&*r.id).wait().unwrap().doc, first.to_json());
    let tabs = store.tabs(&*workspace).wait().unwrap();
    assert_eq!(tabs[1].draft.as_ref().unwrap().doc, second.to_json());
    // Nobody is told about a save that did not happen. Only the draft of the second tab
    // was written in the meantime.
    assert_eq!(
        std::iter::from_fn(|| events.try_next()).collect::<Vec<_>>(),
        [StoreEvent::DraftSaved {
            tab_id: "two".into()
        }]
    );

    // "Save as new": another request, and the tab now belongs to it.
    let new = store
        .save_new_request(
            Place::in_collection(&*c.id),
            second.to_json(),
            Some("two".into()),
        )
        .wait()
        .unwrap();
    assert_ne!(new.row.id, r.id);
    assert_eq!((new.rev, new.collection_id.as_str()), (1, c.id.as_str()));
    let copy = store.load_node(&*new.row.id).wait().unwrap();
    assert_eq!(
        Item::parse(&copy.doc).unwrap().id().as_deref(),
        Some(new.row.id.as_str())
    );
    let tabs = store.tabs(&*workspace).wait().unwrap();
    assert_eq!(tabs[1].target_id.as_deref(), Some(new.row.id.as_str()));
    assert_eq!((tabs[1].base_rev, &tabs[1].draft), (Some(1), &None));
    assert_eq!(outline(&store, &c.id), ["Login", "Login"]);

    // "Overwrite": save again on top of the revision that the conflict named.
    assert_eq!(
        store
            .save_node(&*r.id, second.to_json(), 2, None)
            .wait()
            .unwrap(),
        3
    );

    // What cannot be saved.
    let folder = store
        .create_folder(Place::in_collection(&*c.id), "F")
        .wait()
        .unwrap();
    let with_children = r#"{"name":"F","item":[{"name":"smuggled"}]}"#;
    for (id, rev, doc) in [
        (&folder.id, 1, second.to_json()),
        (&folder.id, 1, with_children.to_owned()),
        (&r.id, 3, r#"{"name":"F","item":[]}"#.to_owned()),
        (&r.id, 3, "[]".to_owned()),
    ] {
        let error = store.save_node(&**id, doc, rev, None).wait().unwrap_err();
        assert!(matches!(error, StoreError::Invalid(_)), "{error}");
    }
    assert!(matches!(
        store.save_node(&*r.id, "{", 3, None).wait(),
        Err(StoreError::Json(_))
    ));
    assert!(matches!(
        store.save_node("gone", "{}", 1, None).wait(),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        store.load_node("gone").wait(),
        Err(StoreError::NotFound(_))
    ));

    // The root of the collection is saved the same way.
    let root = store.load_collection(&*c.id).wait().unwrap();
    let mut edited = Collection::parse(&root.doc).unwrap();
    edited.set_description(Some("all about C"));
    edited.set_name("C2");
    assert_eq!(
        store
            .save_collection(&*c.id, edited.to_json(), 1, None)
            .wait()
            .unwrap(),
        2
    );
    assert!(matches!(
        store
            .save_collection(&*c.id, edited.to_json(), 1, None)
            .wait(),
        Err(StoreError::Conflict { current_rev: 2 })
    ));
    assert_eq!(
        store.sidebar(&*workspace).wait().unwrap()[0]
            .collection
            .name,
        "C2"
    );
    assert!(export(&store, &c.id).contains(r#""description":"all about C""#));
    let smuggled = edited
        .to_json()
        .replacen(r#""item":[]"#, r#""item":[{"name":"x"}]"#, 1);
    assert!(matches!(
        store.save_collection(&*c.id, smuggled, 2, None).wait(),
        Err(StoreError::Invalid(_))
    ));
    drop(store);
    integrity(&dir);
}

/// A request that was never saved lives as a tab with a draft until it is saved somewhere.
#[test]
fn a_request_that_was_never_saved_is_saved_from_its_tab() {
    let (_dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let folder = store
        .create_folder(Place::in_collection(&*c.id), "F")
        .wait()
        .unwrap();
    request_tab(&store, &workspace, "new", None);
    let mut item = Item::new_request("made by the ui", "Untitled Request");
    item.set_url("{{base}}/users/:id").unwrap();
    store
        .put_draft(draft("new", &item.to_json()), Instant::now())
        .unwrap();
    let tabs = store.tabs(&*workspace).wait().unwrap();
    assert_eq!(
        (tabs[0].target_id.as_deref(), &tabs[0].target),
        (None, &None)
    );
    assert_eq!(tabs[0].draft.as_ref().unwrap().doc, item.to_json());

    let saved = store
        .save_new_request(
            Place::in_folder(&*folder.id),
            item.to_json(),
            Some("new".into()),
        )
        .wait()
        .unwrap();
    assert_eq!(outline(&store, &c.id), ["F", "F/Untitled Request"]);
    assert_eq!(saved.row.url.as_deref(), Some("{{base}}/users/:id"));
    let tabs = store.tabs(&*workspace).wait().unwrap();
    assert_eq!(tabs[0].target_id.as_deref(), Some(saved.row.id.as_str()));
    assert_eq!(tabs[0].draft, None);
    assert_eq!(tabs[0].target.as_ref().unwrap().collection_id, c.id);
    // Not a place for a folder document, and not for something that is no item.
    for doc in [r#"{"name":"f","item":[]}"#, "7"] {
        assert!(matches!(
            store
                .save_new_request(Place::in_collection(&*c.id), doc, None)
                .wait(),
            Err(StoreError::Invalid(_))
        ));
    }
}

const SHOP: &str = r#"{"info":{"_postman_id":"file-id","name":"Shop"},"variable":[{"key":"base","value":"https://shop.example"}],"item":[
    {"name":"Orders","id":"orders-id","description":"everything about orders","item":[
        {"name":"List orders","id":"list-id","request":{"method":"GET","url":"{{base}}/v1/orders?limit=10"},
         "response":[{"id":"example-id","name":"OK","code":200,"body":"[]"},{"name":"Empty","code":204}]},
        {"name":"Trashed","request":"https://example.com/trashed"},
        {"name":"Inner","item":[{"name":"getOrderById","request":{"url":{"raw":"{{base}}/v1/orders/:id"}}}]}]},
    {"name":"Login","request":{"method":"POST","url":"https://auth.example.com/login"}}]}"#;

fn import_shop(store: &StoreHandle, workspace: &str) -> String {
    let workspace = workspace.to_owned();
    store
        .wait(move |s| {
            Ok(common::import(
                &mut s.conn,
                &workspace,
                SHOP,
                &common::vault(),
            ))
        })
        .unwrap()
}

fn id_of(store: &StoreHandle, name: &'static str) -> String {
    store
        .wait(move |s| Ok(common::node_id(&s.conn, name)))
        .unwrap()
}

#[test]
fn a_copy_has_everything_that_is_visible_and_ids_of_its_own() {
    let (dir, store, workspace) = common::store();
    let shop = import_shop(&store, &workspace);
    let orders = id_of(&store, "Orders");
    store
        .delete(ItemId::Node(id_of(&store, "Trashed")))
        .wait()
        .unwrap();
    let before = export(&store, &shop);

    let copy = store.duplicate_node(&*orders).wait().unwrap();
    assert_eq!(copy.name.as_deref(), Some("Orders Copy"));
    // An imported collection is not trusted, and the copy carries that mark itself.
    assert!(copy.untrusted);
    assert_eq!(
        outline(&store, &shop),
        [
            "Orders",
            "Orders/List orders",
            "Orders/Inner",
            "Orders/Inner/getOrderById",
            "Orders Copy",
            "Orders Copy/List orders",
            "Orders Copy/Inner",
            "Orders Copy/Inner/getOrderById",
            "Login"
        ]
    );
    // The copy is the same document, apart from the name and the ids.
    let after = parse(&export(&store, &shop)).unwrap();
    let items = after.get("item").unwrap().as_array().unwrap();
    let list_copy = store
        .wait(|s| {
            Ok(s.conn.query_row(
                "SELECT n.id FROM node n JOIN node p ON p.id = n.parent_id
                 WHERE n.name = 'List orders' AND p.name = 'Orders Copy'",
                [],
                |r| r.get::<_, String>(0),
            )?)
        })
        .unwrap();
    let example_copy: String = {
        let list_copy = list_copy.clone();
        store
            .wait(move |s| {
                Ok(s.conn.query_row(
                    "SELECT id FROM example WHERE node_id = ?1 AND name = 'OK'",
                    [list_copy],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    };
    let normal = to_string(&items[1])
        .replace("Orders Copy", "Orders")
        .replace(&copy.id, "orders-id")
        .replace(&list_copy, "list-id")
        .replace(&example_copy, "example-id");
    assert_eq!(normal, to_string(&items[0]));
    assert_eq!(
        to_string(&items[0]),
        to_string(
            parse(&before)
                .unwrap()
                .get("item")
                .unwrap()
                .as_array()
                .unwrap()
                .first()
                .unwrap()
        )
    );
    assert_eq!(
        store
            .search(&*workspace, "getOrderById", 10)
            .wait()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(store.load_node(&*copy.id).wait().unwrap().rev, 1);

    // A whole collection: items, saved responses and variables.
    let events = store.events();
    let twin = store.duplicate_collection(&*shop).wait().unwrap();
    assert_eq!((twin.name.as_str(), twin.untrusted), ("Shop Copy", true));
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::CollectionsChanged {
            workspace_id: workspace.clone()
        })
    );
    let names: Vec<String> = store
        .sidebar(&*workspace)
        .wait()
        .unwrap()
        .into_iter()
        .map(|tree| tree.collection.name)
        .collect();
    assert_eq!(names, ["Shop", "Shop Copy"]);
    assert_eq!(outline(&store, &twin.id), outline(&store, &shop));
    let original = parse(&export(&store, &shop)).unwrap();
    let copied = parse(&export(&store, &twin.id)).unwrap();
    assert_eq!(
        copied
            .get("info")
            .unwrap()
            .get("_postman_id")
            .unwrap()
            .as_str(),
        Some(twin.id.as_str())
    );
    assert!(copied.get("variable") == original.get("variable"));
    let count = |text: &str, what: &str| text.matches(what).count();
    let (original, copied) = (to_string(&original), to_string(&copied));
    for what in [
        r#""name":"OK""#,
        r#""name":"Empty""#,
        r#""name":"List orders""#,
        "getOrderById",
    ] {
        assert_eq!(count(&copied, what), count(&original, what), "{what}");
    }
    // No id of the original is used twice.
    for id in ["orders-id", "list-id", "example-id", "file-id"] {
        assert_eq!(count(&original, id), 1, "{id}");
        assert_eq!(count(&copied, id), 0, "{id}");
    }
    assert_eq!(count(&copied, "Trashed"), 0);

    // In a collection of the user nothing is marked.
    let own = store.create_collection(&*workspace, "Own").wait().unwrap();
    let request = store
        .create_request(Place::in_collection(&*own.id), "R")
        .wait()
        .unwrap();
    let copy = store.duplicate_node(&*request.id).wait().unwrap();
    assert_eq!(
        (copy.name.as_deref(), copy.untrusted),
        (Some("R Copy"), false)
    );
    assert_eq!(outline(&store, &own.id), ["R", "R Copy"]);
    assert_ne!(
        Item::parse(&store.load_node(&*copy.id).wait().unwrap().doc)
            .unwrap()
            .id()
            .as_deref(),
        Some(request.id.as_str())
    );
    assert!(
        !store
            .duplicate_collection(&*own.id)
            .wait()
            .unwrap()
            .untrusted
    );
    for gone in [
        store.duplicate_node("gone").wait().err(),
        store.duplicate_collection("gone").wait().err(),
    ] {
        assert!(matches!(gone, Some(StoreError::NotFound(_))));
    }
    drop(store);
    integrity(&dir);
}

#[test]
fn moving_keeps_the_content_and_never_makes_scripts_trusted() {
    let (dir, store, workspace) = common::store();
    let one = store.create_collection(&*workspace, "One").wait().unwrap();
    let two = store.create_collection(&*workspace, "Two").wait().unwrap();
    let folder = store
        .create_folder(Place::in_collection(&*one.id), "F")
        .wait()
        .unwrap();
    let inner = store
        .create_folder(Place::in_folder(&*folder.id), "G")
        .wait()
        .unwrap();
    let deep = store
        .create_request(Place::in_folder(&*inner.id), "deep")
        .wait()
        .unwrap();
    let loose = store
        .create_request(Place::in_collection(&*one.id), "loose")
        .wait()
        .unwrap();

    // Into a folder of the same collection, at a chosen place.
    let moved = store
        .move_node(
            &*loose.id,
            at(Parent::Folder(folder.id.clone()), Position::First),
        )
        .wait()
        .unwrap();
    assert!(!moved.marked_untrusted);
    assert_eq!(
        outline(&store, &one.id),
        ["F", "F/loose", "F/G", "F/G/deep"]
    );

    // Never into itself, and only into folders and collections that are there.
    for parent in [&folder.id, &inner.id] {
        assert!(matches!(
            store
                .move_node(&*folder.id, Place::in_folder(&**parent))
                .wait(),
            Err(StoreError::Invalid("A folder can't be moved into itself"))
        ));
    }
    assert!(matches!(
        store
            .move_node(&*folder.id, Place::in_folder(&*deep.id))
            .wait(),
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        store
            .move_node(&*folder.id, Place::in_collection("gone"))
            .wait(),
        Err(StoreError::NotFound("collection"))
    ));
    assert_eq!(
        outline(&store, &one.id),
        ["F", "F/loose", "F/G", "F/G/deep"]
    );

    // To another collection, with everything inside and with what is in its trash.
    store.delete(ItemId::Node(loose.id.clone())).wait().unwrap();
    let events = store.events();
    let moved = store
        .move_node(&*folder.id, Place::in_collection(&*two.id))
        .wait()
        .unwrap();
    assert_eq!(
        (moved.from_collection.as_str(), moved.to_collection.as_str()),
        (one.id.as_str(), two.id.as_str())
    );
    for collection_id in [&one.id, &two.id] {
        assert_eq!(
            events.try_next(),
            Some(StoreEvent::TreeChanged {
                collection_id: collection_id.clone()
            })
        );
    }
    assert_eq!(outline(&store, &one.id), Vec::<String>::new());
    assert_eq!(outline(&store, &two.id), ["F", "F/G", "F/G/deep"]);
    assert_eq!(
        store.load_node(&*deep.id).wait().unwrap().collection_id,
        two.id
    );
    assert_eq!(
        store.load_node(&*folder.id).wait().unwrap().rev,
        1,
        "a move is not a new revision"
    );
    let hit = &store.search(&*workspace, "deep", 5).wait().unwrap()[0];
    assert_eq!(hit.collection_id, two.id);
    store
        .restore(ItemId::Node(loose.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(
        outline(&store, &two.id),
        ["F", "F/loose", "F/G", "F/G/deep"]
    );
    assert!(export(&store, &two.id).contains(r#""name":"deep""#));

    // Architecture section 7.4: what was not trusted stays so in a trusted place.
    let shop = import_shop(&store, &workspace);
    let login = id_of(&store, "Login");
    assert_eq!(
        store.load_node(&*login).wait().unwrap().trust,
        Trust::Untrusted
    );
    let moved = store
        .move_node(&*login, Place::in_folder(&*inner.id))
        .wait()
        .unwrap();
    assert!(moved.marked_untrusted);
    assert_eq!(
        store.load_node(&*login).wait().unwrap().trust,
        Trust::Untrusted
    );
    assert_eq!(
        store.load_node(&*deep.id).wait().unwrap().trust,
        Trust::Trusted
    );
    // Moving on, or copying, changes nothing about it.
    let moved = store
        .move_node(&*login, Place::in_collection(&*one.id))
        .wait()
        .unwrap();
    assert!(!moved.marked_untrusted, "it carries its own mark by now");
    assert!(store.duplicate_node(&*login).wait().unwrap().untrusted);
    // A trusted request that visits an untrusted collection is not trusted there.
    store
        .move_node(&*deep.id, Place::in_collection(&*shop))
        .wait()
        .unwrap();
    assert_eq!(
        store.load_node(&*deep.id).wait().unwrap().trust,
        Trust::Untrusted
    );
    drop(store);
    integrity(&dir);
}

#[test]
fn delete_and_undo_with_open_tabs() {
    let (dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let folder = store
        .create_folder(Place::in_collection(&*c.id), "F")
        .wait()
        .unwrap();
    let inside = store
        .create_request(Place::in_folder(&*folder.id), "inside")
        .wait()
        .unwrap();
    let other = store
        .create_request(Place::in_collection(&*c.id), "other")
        .wait()
        .unwrap();
    assert_eq!(store.last_deleted(&*workspace).wait().unwrap(), None);
    assert_eq!(
        store.restore_last_deleted(&*workspace).wait().unwrap(),
        None
    );

    let folder_tab = NewTab {
        id: "folder".into(),
        ..NewTab::new(&*workspace, TabKind::Folder).showing(&*folder.id, 1)
    };
    store.open_tab(folder_tab).wait().unwrap();
    request_tab(&store, &workspace, "inside", Some((&inside.id, 1)));
    request_tab(&store, &workspace, "other", Some((&other.id, 1)));
    let collection_tab = NewTab {
        id: "collection".into(),
        ..NewTab::new(&*workspace, TabKind::Collection).showing(&*c.id, 1)
    };
    store.open_tab(collection_tab).wait().unwrap();
    let folder_doc = store.load_node(&*folder.id).wait().unwrap().doc;
    let unsaved = folder_doc.replacen('{', r#"{"description":"not saved yet","#, 1);
    store
        .put_draft(draft("folder", &unsaved), Instant::now())
        .unwrap();
    store
        .put_draft(
            draft("inside", r#"{"name":"inside","request":"typed"}"#),
            Instant::now(),
        )
        .unwrap();

    // Delete the folder.
    let events = store.events();
    let deleted = store
        .delete(ItemId::Node(folder.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(deleted.closed_tabs, ["folder"]);
    let heard: Vec<StoreEvent> = std::iter::from_fn(|| events.try_next()).collect();
    assert_eq!(
        heard,
        [
            StoreEvent::TreeChanged {
                collection_id: c.id.clone()
            },
            StoreEvent::TabsChanged {
                workspace_id: workspace.clone()
            },
            StoreEvent::Deleted {
                item: ItemId::Node(folder.id.clone())
            },
        ]
    );
    assert_eq!(outline(&store, &c.id), ["other"]);
    assert!(
        store
            .search(&*workspace, "inside", 5)
            .wait()
            .unwrap()
            .is_empty()
    );
    // The tab of the folder is closed with its unsaved content. The tab of the request
    // inside stays open, as a request that is not saved anywhere.
    let tabs = store.tabs(&*workspace).wait().unwrap();
    assert_eq!(tab_ids(&tabs), ["inside", "other", "collection"]);
    assert!(tabs[0].target.as_ref().unwrap().deleted);
    assert!(tabs[0].draft.is_some());
    assert!(!tabs[1].target.as_ref().unwrap().deleted);
    let closed = store.closed_tabs(&*workspace).wait().unwrap();
    assert_eq!(tab_ids(&closed), ["folder"]);
    assert_eq!(closed[0].draft.as_ref().unwrap().doc, unsaved);
    // Saving into the trash is refused; the draft stays.
    assert!(matches!(
        store
            .save_node(
                &*inside.id,
                r#"{"name":"inside","request":"typed"}"#,
                1,
                Some("inside".into())
            )
            .wait(),
        Err(StoreError::NotFound(_))
    ));
    assert!(store.load_node(&*inside.id).wait().unwrap().deleted);
    let last = store.last_deleted(&*workspace).wait().unwrap().unwrap();
    assert_eq!(
        (last.item, last.name.as_deref()),
        (ItemId::Node(folder.id.clone()), Some("F"))
    );

    // Undo.
    let restored = store
        .restore(ItemId::Node(folder.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(
        (restored.to, restored.reopened_tabs.as_slice()),
        (RestoredTo::SamePlace, &["folder".to_owned()][..])
    );
    assert_eq!(outline(&store, &c.id), ["F", "F/inside", "other"]);
    let tabs = store.tabs(&*workspace).wait().unwrap();
    assert_eq!(tab_ids(&tabs), ["folder", "inside", "other", "collection"]);
    assert_eq!(tabs[0].draft.as_ref().unwrap().doc, unsaved);
    assert!(!tabs[1].target.as_ref().unwrap().deleted);
    assert_eq!(
        store.search(&*workspace, "inside", 5).wait().unwrap().len(),
        1
    );
    expect_event(&events, |event| {
        *event
            == StoreEvent::Restored {
                item: ItemId::Node(folder.id.clone()),
            }
    });
    assert!(matches!(
        store.restore(ItemId::Node(folder.id.clone())).wait(),
        Err(StoreError::NotFound(_))
    ));

    // The whole collection: its tab and the folder tab close, and "Restore last deleted"
    // brings all of it back.
    let deleted = store
        .delete(ItemId::Collection(c.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(deleted.closed_tabs, ["folder", "collection"]);
    assert!(store.sidebar(&*workspace).wait().unwrap().is_empty());
    assert!(store.load_collection(&*c.id).wait().unwrap().deleted);
    assert!(matches!(
        store
            .create_request(Place::in_collection(&*c.id), "x")
            .wait(),
        Err(StoreError::NotFound(_))
    ));
    let restored = store
        .restore_last_deleted(&*workspace)
        .wait()
        .unwrap()
        .unwrap();
    assert_eq!(restored.item, ItemId::Collection(c.id.clone()));
    assert_eq!(restored.reopened_tabs, ["folder", "collection"]);
    assert_eq!(
        tab_ids(&store.tabs(&*workspace).wait().unwrap()),
        ["folder", "inside", "other", "collection"]
    );
    assert_eq!(outline(&store, &c.id), ["F", "F/inside", "other"]);

    // A request whose folder is gone when it comes back goes to the top of the collection.
    store
        .delete(ItemId::Node(inside.id.clone()))
        .wait()
        .unwrap();
    store
        .delete(ItemId::Node(folder.id.clone()))
        .wait()
        .unwrap();
    let restored = store
        .restore(ItemId::Node(inside.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(restored.to, RestoredTo::CollectionRoot);
    assert_eq!(outline(&store, &c.id), ["other", "inside"]);
    drop(store);
    integrity(&dir);
}

#[test]
fn nothing_of_a_document_shows_in_debug_output_or_errors() {
    let (_dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let r = store
        .create_request(Place::in_collection(&*c.id), "s3cret-name")
        .wait()
        .unwrap();
    let node = store.load_node(&*r.id).wait().unwrap();
    let root = store.load_collection(&*c.id).wait().unwrap();
    let text = format!(
        "{node:?} {root:?} {:?}",
        draft("t", r#"{"token":"s3cret-token"}"#)
    );
    assert!(!text.contains("s3cret"), "{text}");
    // A document that is not JSON: the error names the place, not the content.
    let error = store
        .save_node(&*r.id, r#"{"token":"s3cret-token""#, 1, None)
        .wait()
        .unwrap_err();
    let shown = AppError::from(&error);
    let all = format!("{error} {error:?} {shown:?}");
    assert!(!all.contains("s3cret"), "{all}");
    assert_eq!(shown.code.as_str(), "store.damaged");
    assert!(collection::load_doc(&db::open(_dir.path()).unwrap(), &r.id).is_ok());
}

#[test]
fn the_dates_of_an_item_tell_when_it_was_made_and_last_saved() {
    let (_dir, store, workspace) = common::store();
    let before = api_store::now_ms();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let r = store
        .create_request(Place::in_collection(&*c.id), "R")
        .wait()
        .unwrap();
    let made = store.item_dates(ItemId::Node(r.id.clone())).wait().unwrap();
    assert!(made.created_ms >= before && made.created_ms <= api_store::now_ms());
    assert_eq!(made.updated_ms, made.created_ms);

    std::thread::sleep(Duration::from_millis(5));
    let mut item = Item::parse(&store.load_node(&*r.id).wait().unwrap().doc).unwrap();
    item.set_url("https://example.test/a").unwrap();
    store
        .save_node(&*r.id, item.to_json(), 1, None)
        .wait()
        .unwrap();
    let saved = store.item_dates(ItemId::Node(r.id.clone())).wait().unwrap();
    assert_eq!(saved.created_ms, made.created_ms);
    assert!(saved.updated_ms > made.updated_ms);

    let root = store
        .item_dates(ItemId::Collection(c.id.clone()))
        .wait()
        .unwrap();
    assert!(root.created_ms >= before);
    // Something that is not there is an error, not a date.
    let error = store
        .item_dates(ItemId::Node("no-such-item".to_owned()))
        .wait()
        .unwrap_err();
    assert!(matches!(error, StoreError::NotFound("item")), "{error:?}");
}
