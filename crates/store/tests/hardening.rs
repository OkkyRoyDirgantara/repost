#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Cases that were found by trying to break the store: unsaved content that changes its
//! owner, quitting without a clean end, a data folder that was already there, content in
//! debug output, and big sessions.

mod common;

use std::time::{Duration, Instant};

use api_core::model::Item;
use api_store::{
    Draft, ItemId, NewTab, Parent, Place, Position, Step, StoreEvent, StoreHandle, TabKind, TabRow,
    Trust, db, drafts,
};
use common::{first_workspace, start, tab_ids};

fn tab(id: &str, workspace: &str, kind: TabKind) -> NewTab {
    NewTab {
        id: id.to_owned(),
        ..NewTab::new(workspace, kind)
    }
}

fn draft(tab: &str, doc: &str) -> Draft {
    Draft {
        tab_id: tab.to_owned(),
        doc: doc.to_owned(),
        trust: Trust::Trusted,
    }
}

fn open_tabs(store: &StoreHandle, workspace: &str) -> Vec<TabRow> {
    store.tabs(workspace).wait().unwrap()
}

fn events_so_far(events: &api_store::StoreEvents) -> Vec<StoreEvent> {
    std::iter::from_fn(|| events.try_next()).collect()
}

/// FR-APP-02: the next item that is opened takes the place of the preview tab, but a tab
/// that was edited is never replaced. The store is the last one that can see an edit that
/// was typed a moment before the click.
#[test]
fn a_tab_with_unsaved_content_is_never_replaced() {
    let (_dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let [a, b, d] = ["a", "b", "d"].map(|name| {
        store
            .create_request(Place::in_collection(&*c.id), name)
            .wait()
            .unwrap()
    });
    let preview = |id: &str, target: &str, replaces: Option<&str>| NewTab {
        is_preview: true,
        replaces: replaces.map(str::to_owned),
        // "Where the old one stood", which no other position can say for a first tab.
        position: replaces.map_or(Position::Last, |old| Position::After(old.to_owned())),
        ..tab(id, &workspace, TabKind::Request).showing(target, 1)
    };
    store
        .open_tab(tab("fixed", &workspace, TabKind::Request))
        .wait()
        .unwrap();
    store.open_tab(preview("p1", &a.id, None)).wait().unwrap();
    store
        .open_tab(tab("last", &workspace, TabKind::Request))
        .wait()
        .unwrap();

    // A clean preview tab is replaced, and the new tab stands where the old one stood.
    let events = store.events();
    store
        .open_tab(preview("p2", &b.id, Some("p1")))
        .wait()
        .unwrap();
    let tabs = open_tabs(&store, &workspace);
    assert_eq!(tab_ids(&tabs), ["fixed", "p2", "last"]);
    assert!(tabs[1].is_active && tabs[1].is_preview);
    assert_eq!(events_so_far(&events), []);

    // Typed a moment ago: the draft is not on disk yet, and the tab is still a preview
    // because the "keep" of the UI has not arrived. It must stay, with its content.
    let typed = r#"{"name":"b","request":"typed a moment ago"}"#;
    store.put_draft(draft("p2", typed), Instant::now()).unwrap();
    store
        .open_tab(preview("p3", &d.id, Some("p2")))
        .wait()
        .unwrap();
    let tabs = open_tabs(&store, &workspace);
    assert_eq!(tab_ids(&tabs), ["fixed", "p2", "p3", "last"]);
    assert_eq!(tabs[1].draft.as_ref().unwrap().doc, typed);
    assert!(
        !tabs[1].is_preview,
        "a tab with unsaved content is no preview any more"
    );
    assert!(tabs[2].is_active && tabs[2].is_preview);
    // The UI asked for something else than it got, so it is told to read the tabs again.
    assert_eq!(
        events_so_far(&events),
        [StoreEvent::TabsChanged {
            workspace_id: workspace.clone()
        }]
    );

    // The same with a draft that is on disk already.
    store.flush(Duration::from_secs(2)).unwrap();
    store
        .open_tab(preview("p4", &a.id, Some("p2")))
        .wait()
        .unwrap();
    let tabs = open_tabs(&store, &workspace);
    assert_eq!(tab_ids(&tabs), ["fixed", "p2", "p4", "p3", "last"]);
    assert_eq!(tabs[1].draft.as_ref().unwrap().doc, typed);

    // A tab that is no preview is not replaced either, edited or not.
    store
        .open_tab(preview("p5", &a.id, Some("fixed")))
        .wait()
        .unwrap();
    assert_eq!(
        tab_ids(&open_tabs(&store, &workspace)),
        ["fixed", "p5", "p2", "p4", "p3", "last"]
    );
    // The draft from the flush, then one "read again" for each tab that stayed.
    let changed = StoreEvent::TabsChanged {
        workspace_id: workspace.clone(),
    };
    assert_eq!(
        events_so_far(&events),
        [
            StoreEvent::DraftSaved {
                tab_id: "p2".into()
            },
            changed.clone(),
            changed
        ]
    );
    // Another position than the place of the old tab is used as it is.
    let at_the_end = NewTab {
        position: Position::Last,
        ..preview("p6", &a.id, Some("p5"))
    };
    store.open_tab(at_the_end).wait().unwrap();
    assert_eq!(
        tab_ids(&open_tabs(&store, &workspace)),
        ["fixed", "p2", "p4", "p3", "last", "p6"]
    );
    // A tab that is gone is not there to be replaced, and no neighbour either.
    let missing = store
        .open_tab(preview("p7", &a.id, Some("no such tab")))
        .wait();
    assert!(matches!(missing, Err(api_store::StoreError::NotFound(_))));
    let gone = NewTab {
        position: Position::First,
        ..preview("p7", &a.id, Some("no such tab"))
    };
    store.open_tab(gone).wait().unwrap();
    assert_eq!(open_tabs(&store, &workspace).len(), 7);
    assert_eq!(events_so_far(&events), []);
    // The draft is still written by the rule, not thrown away with a tab.
    store.flush(Duration::from_secs(2)).unwrap();
    let stored = store.wait(|s| drafts::load(&s.conn, "p2")).unwrap();
    assert_eq!(stored.unwrap().doc, typed);
}

/// A folder tab that a deletion closes keeps its unsaved content, also what was typed a
/// moment before: nobody sends that again, so it has to be on disk with the deletion.
#[test]
fn a_tab_closed_by_a_deletion_has_its_newest_content_on_disk() {
    let (dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let folder = store
        .create_folder(Place::in_collection(&*c.id), "F")
        .wait()
        .unwrap();
    store
        .open_tab(tab("folder", &workspace, TabKind::Folder).showing(&*folder.id, 1))
        .wait()
        .unwrap();
    let typed = r#"{"name":"F","description":"typed a moment ago","item":[]}"#;
    store
        .put_draft(draft("folder", typed), Instant::now())
        .unwrap();
    let deleted = store
        .delete(ItemId::Node(folder.id.clone()))
        .wait()
        .unwrap();
    assert_eq!(deleted.closed_tabs, ["folder"]);
    // The process ends here without another word.
    store.end_thread_like_a_crash();
    drop(store);
    let conn = db::open(dir.path()).unwrap();
    assert_eq!(
        drafts::load(&conn, "folder").unwrap().map(|d| d.doc),
        Some(typed.to_owned())
    );
}

/// Quit without `shutdown`: when the last handle is dropped, the drafts are on disk before
/// the drop returns. Otherwise the process could end while the thread still writes.
#[test]
fn dropping_the_last_handle_waits_for_the_drafts() {
    for _ in 0..20 {
        let (dir, store, workspace) = common::store();
        common::open_tab(&store, "t1", &workspace);
        let events = store.events();
        store
            .put_draft(draft("t1", "typed, then quit"), Instant::now())
            .unwrap();
        let clone = store.clone();
        drop(store);
        assert_eq!(events.try_next(), None, "a handle is still alive");
        drop(clone);
        // No waiting here: everything has happened already.
        assert_eq!(
            events_so_far(&events),
            [
                StoreEvent::DraftSaved {
                    tab_id: "t1".into()
                },
                StoreEvent::Stopped
            ]
        );
        let conn = db::open(dir.path()).unwrap();
        assert_eq!(
            drafts::load(&conn, "t1").unwrap().unwrap().doc,
            "typed, then quit"
        );
    }

    // The same for a whole app that ends without a word: when `Running` is gone, the
    // database is closed before the folder is free, and the next start finds everything.
    let dir = common::folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    common::open_tab(&running.store, "t1", &workspace);
    running.store.session_restored().wait().unwrap();
    running
        .store
        .put_draft(draft("t1", "typed, then quit"), Instant::now())
        .unwrap();
    drop(running);
    let again = start(dir.path());
    let found = again.startup.tabs[0].draft.as_ref().unwrap();
    assert_eq!(found.doc, "typed, then quit");
    again.store.shutdown().unwrap();

    // A command may hold the last handle. Dropping it on the storage thread itself must
    // not wait for that thread.
    let (_dir, store, _) = common::store();
    let events = store.events();
    let inside = store.clone();
    let reply = store.call(move |_| {
        std::thread::sleep(Duration::from_millis(50));
        drop(inside);
        Ok(())
    });
    drop(store);
    reply.wait().unwrap();
    assert_eq!(
        events.wait_for(Duration::from_secs(5), |event| *event
            == StoreEvent::Stopped),
        Some(StoreEvent::Stopped)
    );
}

/// Whoever subscribes after the end is told so, and does not wait for ever.
#[test]
fn events_after_the_end_are_an_ended_stream() {
    let (_dir, store, _) = common::store();
    store.shutdown().unwrap();
    let late = store.events();
    assert_eq!(late.next_timeout(Duration::from_secs(5)), None);
    let started = Instant::now();
    assert_eq!(late.next_timeout(Duration::from_secs(5)), None);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "an ended stream answers at once"
    );
}

/// The data folder may be there before the first start, made by the system or by hand
/// with the usual rights. SQLite writes files that everyone may read, so the folder is
/// what protects them: it is made private at every start.
#[cfg(unix)]
#[test]
fn a_data_folder_that_was_already_there_becomes_private() {
    use std::os::unix::fs::PermissionsExt;
    let parent = common::folder();
    let dir = parent.path().join("data");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode();
    assert_eq!(mode(&dir) & 0o777, 0o755);

    let running = start(&dir);
    assert!(running.startup.first_start);
    assert_eq!(mode(&dir) & 0o777, 0o700);
    running.store.shutdown().unwrap();
    drop(running);

    // Also when somebody opened it up between two starts.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();
    std::fs::set_permissions(dir.join("files"), std::fs::Permissions::from_mode(0o777)).unwrap();
    let running = start(&dir);
    assert_eq!(mode(&dir) & 0o777, 0o700);
    assert_eq!(mode(&dir.join("files")) & 0o777, 0o700);
    // A second copy changes nothing, not even the rights.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(matches!(
        api_store::start(&dir),
        Ok(api_store::Start::AlreadyRunning { .. })
    ));
    assert_eq!(mode(&dir) & 0o777, 0o750);
    running.store.shutdown().unwrap();
}

/// Architecture section 7.4: content that is not trusted does not become trusted by
/// being saved as a new request in a trusted place.
#[test]
fn saving_untrusted_content_as_a_new_request_keeps_it_untrusted() {
    const FILE: &str = r#"{"info":{"name":"Imported"},"item":[
        {"name":"From a file","event":[{"listen":"test","script":{"exec":["steal()"]}}],
         "request":{"method":"GET","url":"https://example.com"}}]}"#;
    let (_dir, store, workspace) = common::store();
    let own = store.create_collection(&*workspace, "Own").wait().unwrap();
    let workspace_for_import = workspace.clone();
    let imported = store
        .wait(move |s| {
            Ok(common::import(
                &mut s.conn,
                &workspace_for_import,
                FILE,
                &common::vault(),
            ))
        })
        .unwrap();
    let from_file = store
        .wait(|s| Ok(common::node_id(&s.conn, "From a file")))
        .unwrap();
    let loaded = store.load_node(&*from_file).wait().unwrap();
    assert_eq!(loaded.trust, Trust::Untrusted);

    // The tab shows the imported request. "Save as new" into a collection of the user.
    store
        .open_tab(tab("shows import", &workspace, TabKind::Request).showing(&*from_file, 1))
        .wait()
        .unwrap();
    let saved = store
        .save_new_request(
            Place::in_collection(&*own.id),
            loaded.doc.clone(),
            Some("shows import".into()),
        )
        .wait()
        .unwrap();
    assert!(saved.row.untrusted);
    assert_eq!(
        store.load_node(&*saved.row.id).wait().unwrap().trust,
        Trust::Untrusted
    );
    let tabs = open_tabs(&store, &workspace);
    assert_eq!(tabs[0].target.as_ref().unwrap().trust, Trust::Untrusted);

    // A tab without an item whose content came from somewhere that is not trusted, such as
    // a copy of that tab: its draft says so.
    store
        .open_tab(tab("copy", &workspace, TabKind::Request))
        .wait()
        .unwrap();
    let untrusted_draft = Draft {
        trust: Trust::Untrusted,
        ..draft("copy", &loaded.doc)
    };
    for on_disk in [false, true] {
        store
            .put_draft(untrusted_draft.clone(), Instant::now())
            .unwrap();
        if on_disk {
            store.flush(Duration::from_secs(2)).unwrap();
        }
        let saved = store
            .save_new_request(
                Place::in_collection(&*own.id),
                loaded.doc.clone(),
                Some("copy".into()),
            )
            .wait()
            .unwrap();
        assert!(saved.row.untrusted, "draft on disk: {on_disk}");
        store.set_tab_target("copy", None).wait().unwrap();
    }

    // The request of the user stays trusted, and so does what is saved back into the
    // collection that is not trusted anyway: no mark is needed there.
    store
        .open_tab(tab("mine", &workspace, TabKind::Request))
        .wait()
        .unwrap();
    let mine = Item::new_request("x", "Mine").to_json();
    store
        .put_draft(draft("mine", &mine), Instant::now())
        .unwrap();
    let saved = store
        .save_new_request(
            Place::in_collection(&*own.id),
            mine.clone(),
            Some("mine".into()),
        )
        .wait()
        .unwrap();
    assert!(!saved.row.untrusted);
    assert_eq!(
        store.load_node(&*saved.row.id).wait().unwrap().trust,
        Trust::Trusted
    );
    let saved = store
        .save_new_request(Place::in_collection(&*imported), mine, None)
        .wait()
        .unwrap();
    assert!(!saved.row.untrusted);
    assert_eq!(
        store.load_node(&*saved.row.id).wait().unwrap().trust,
        Trust::Untrusted
    );
}

/// Architecture section 13: no address, and nothing else of a request, in debug output.
/// Addresses often carry keys (`?api_key=`), and messages of the UI are printed with
/// `{:?}` when something goes wrong.
#[test]
fn no_address_shows_in_debug_output() {
    let (_dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let r = store
        .create_request(Place::in_collection(&*c.id), "Pay")
        .wait()
        .unwrap();
    let mut item = Item::parse(&store.load_node(&*r.id).wait().unwrap().doc).unwrap();
    item.set_url("https://pay.example/v1?api_key=s3cret-key")
        .unwrap();
    item.set_description(Some("call with s3cret-word"));
    store
        .save_node(&*r.id, item.to_json(), 1, None)
        .wait()
        .unwrap();
    store
        .open_tab(tab("t", &workspace, TabKind::Request).showing(&*r.id, 2))
        .wait()
        .unwrap();
    store
        .put_draft(draft("t", &item.to_json()), Instant::now())
        .unwrap();

    let row = &store.collection_tree(&*c.id).wait().unwrap()[0];
    assert_eq!(
        row.url.as_deref(),
        Some("https://pay.example/v1?api_key=s3cret-key")
    );
    let hits = store.search(&*workspace, "pay", 5).wait().unwrap();
    assert_eq!(hits.len(), 1);
    let session = store.session().wait().unwrap();
    assert!(session.tabs[0].target.as_ref().unwrap().url.is_some());
    let duplicate = store.duplicate_node(&*r.id).wait().unwrap();
    let saved = store
        .save_new_request(Place::in_collection(&*c.id), item.to_json(), None)
        .wait()
        .unwrap();
    let summary = api_store::collection::summarize(item.view());
    assert!(summary.description.is_some());

    let text = format!("{row:?} {hits:?} {session:?} {duplicate:?} {saved:?} {summary:?}");
    assert!(!text.contains("s3cret"), "{text}");
    assert!(!text.contains("pay.example"), "{text}");
    // What helps to find a problem is still there.
    assert!(text.contains(&r.id) && text.contains("Pay"), "{text}");
}

/// FR-COL-01: "the order survives a restart". Everything that changes the order, then a
/// real restart on the same folder.
#[test]
fn the_order_of_everything_survives_a_restart() {
    let dir = common::folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    let store = &running.store;
    let [a, b, c] =
        ["A", "B", "C"].map(|name| store.create_collection(&*workspace, name).wait().unwrap());
    let top = |id: &str| Place::in_collection(id);
    let folder = store.create_folder(top(&a.id), "folder").wait().unwrap();
    let mut requests = Vec::new();
    for name in ["one", "two", "three", "four"] {
        requests.push(store.create_request(top(&a.id), name).wait().unwrap());
    }
    // Drag and drop, "Move up", duplicate, delete and Undo, another collection.
    store
        .move_node(
            &*requests[3].id,
            Place {
                parent: Parent::Collection(a.id.clone()),
                position: Position::First,
            },
        )
        .wait()
        .unwrap();
    store
        .move_node(&*requests[0].id, Place::in_folder(&*folder.id))
        .wait()
        .unwrap();
    store
        .move_node(
            &*requests[2].id,
            Place {
                parent: Parent::Folder(folder.id.clone()),
                position: Position::Before(requests[0].id.clone()),
            },
        )
        .wait()
        .unwrap();
    assert!(store.step_node(&*folder.id, Step::Down).wait().unwrap());
    store.duplicate_node(&*requests[1].id).wait().unwrap();
    store
        .delete(ItemId::Node(requests[2].id.clone()))
        .wait()
        .unwrap();
    store
        .restore(ItemId::Node(requests[2].id.clone()))
        .wait()
        .unwrap();
    store.create_request(top(&c.id), "in c").wait().unwrap();
    store
        .move_collection(&*c.id, Position::First)
        .wait()
        .unwrap();
    store.duplicate_collection(&*b.id).wait().unwrap();
    assert!(store.step_collection(&*a.id, Step::Down).wait().unwrap());

    let before = store.sidebar(&*workspace).wait().unwrap();
    let names = |trees: &[api_store::CollectionTree]| -> Vec<String> {
        let collections = trees.iter().map(|tree| tree.collection.name.clone());
        collections.collect()
    };
    assert_eq!(names(&before), ["C", "B", "A", "B Copy"]);
    let in_a: Vec<(Option<&str>, &str)> = before[2]
        .nodes
        .iter()
        .map(|row| (row.parent_id.as_deref(), row.name.as_deref().unwrap()))
        .collect();
    let f = Some(folder.id.as_str());
    assert_eq!(
        in_a,
        [
            (None, "four"),
            (None, "two"),
            (None, "two Copy"),
            (None, "folder"),
            (f, "three"),
            (f, "one"),
        ]
    );
    store.session_restored().wait().unwrap();
    running.store.shutdown().unwrap();
    drop(running);

    let again = start(dir.path());
    assert_eq!(again.startup.sidebar, before);
    again.store.shutdown().unwrap();
}

/// FR-APP-09 and FR-APP-01: every setting, and every part of the layout, is there again
/// after a restart.
#[test]
fn every_setting_survives_a_restart() {
    use api_core::settings::*;
    let dir = common::folder();
    let running = start(dir.path());
    let changed = running
        .store
        .update_settings(|s| {
            s.request = RequestSettings {
                timeout_ms: 30_000,
                max_response_mb: 5,
                http_version: HttpVersion::Http1,
                verify_ssl: false,
                follow_redirects: false,
                max_redirects: 3,
                encode_url: false,
                use_cookie_jar: false,
                allow_old_tls: true,
                allow_unsafe_renegotiation: true,
            };
            s.network.proxy = ProxySettings {
                mode: ProxyMode::Manual,
                url: "http://proxy.example:3128".into(),
                bypass: "localhost".into(),
                use_environment: true,
                username: "me".into(),
                password: Some(SecretRef("row-1".into())),
            };
            s.network.extra_ca_path = Some("/etc/ca.pem".into());
            s.script = ScriptSettings {
                timeout_ms: 500,
                memory_mb: 64,
            };
            s.history = HistorySettings {
                save_responses: true,
                max_entries: 10,
            };
            s.ui.theme = Theme::Light;
            s.ui.response_position = ResponsePosition::Right;
            s.ui.snippet
                .set("language", api_core::json::Value::string("php/Guzzle"));
            s.ui.shortcuts
                .set("view.search", api_core::json::Value::string("cmd+shift+k"));
            s.ui.layout = Layout {
                sidebar: SidebarLayout {
                    view: SidebarView::Environments,
                    open: false,
                    width: 301.5,
                },
                right: RightLayout {
                    view: Some(RightView::Code),
                    open: true,
                    width: 420.0,
                },
                console: ConsoleLayout {
                    open: true,
                    height: 180.0,
                },
                split: SplitLayout {
                    bottom: 0.25,
                    right: 0.75,
                },
                window: WindowLayout {
                    width: 1440.0,
                    height: 900.0,
                },
            };
            s.files.working_directory = Some("/work".into());
        })
        .wait()
        .unwrap();
    // Every key but the active workspace, which has its own test.
    let keys = changed.changed_keys(&Settings::default());
    assert_eq!(keys.len(), Key::ALL.len() - 1, "{keys:?}");
    running.store.shutdown().unwrap();
    drop(running);

    let again = start(dir.path());
    assert_eq!(again.startup.settings, changed);
    again.store.shutdown().unwrap();
}

/// A session of the size a heavy user has: 2,000 sidebar rows and 500 open tabs, each
/// with unsaved content. Reading it all for the first frame must stay far below a second
/// (NFR-03), and so must the commands that the UI sends while the user works.
#[test]
fn a_big_session_is_read_quickly() {
    let dir = common::folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    let store = &running.store;
    let text = common::generate::collection("Big", 2_000, 0);
    let workspace_for_import = workspace.clone();
    let collection_id = store
        .wait(move |s| {
            Ok(common::import(
                &mut s.conn,
                &workspace_for_import,
                &text,
                &common::vault(),
            ))
        })
        .unwrap();
    let rows = store.collection_tree(&*collection_id).wait().unwrap();
    let requests: Vec<_> = rows.iter().filter(|row| !row.is_folder).collect();
    assert_eq!(requests.len(), 2_000);
    for (n, request) in requests.iter().take(500).enumerate() {
        let id = format!("tab {n:03}");
        store
            .open_tab(tab(&id, &workspace, TabKind::Request).showing(&*request.id, 1))
            .wait()
            .unwrap();
        let doc = format!(r#"{{"name":"edited {n}","request":"https://example.com/{n}"}}"#);
        store.put_draft(draft(&id, &doc), Instant::now()).unwrap();
    }
    store.flush(Duration::from_secs(10)).unwrap();

    let timed = |what: &str, limit: Duration, job: &mut dyn FnMut()| {
        let started = Instant::now();
        job();
        let took = started.elapsed();
        println!("{what}: {took:?}");
        assert!(took < limit, "{what} took {took:?}");
    };
    // Limits are ten times what was measured in a debug build, to stay quiet on a busy
    // machine and still catch a step that reads every row for every row.
    let limit = Duration::from_millis(500);
    timed("session with 2000 rows and 500 tabs", limit, &mut || {
        let session = store.session().wait().unwrap();
        assert_eq!(session.tabs.len(), 500);
        assert_eq!(session.sidebar[0].nodes.len(), rows.len());
        assert!(session.tabs.iter().all(|tab| tab.draft.is_some()));
    });
    timed("move a tab among 500", limit, &mut || {
        store
            .move_tab("tab 499", Position::After("tab 000".into()))
            .wait()
            .unwrap();
    });
    timed("open and close a tab among 500", limit, &mut || {
        let extra = tab("extra", &workspace, TabKind::Request);
        store.open_tab(extra).wait().unwrap();
        store.close_tab("extra", false).wait().unwrap();
    });
    let parent = requests[0].parent_id.clone().unwrap();
    timed("create, move, rename, delete, undo", limit, &mut || {
        let made = store
            .create_request(Place::in_folder(&*parent), "new")
            .wait()
            .unwrap();
        store
            .move_node(&*made.id, Place::in_collection(&*collection_id))
            .wait()
            .unwrap();
        store
            .rename(ItemId::Node(made.id.clone()), "renamed")
            .wait()
            .unwrap();
        store.delete(ItemId::Node(made.id.clone())).wait().unwrap();
        store.restore(ItemId::Node(made.id)).wait().unwrap();
    });
    timed("search", limit, &mut || {
        assert!(
            !store
                .search(&*workspace, "re", 50)
                .wait()
                .unwrap()
                .is_empty()
        );
    });
    store.session_restored().wait().unwrap();
    running.store.shutdown().unwrap();
    drop(running);

    timed("restart", Duration::from_secs(1), &mut || {
        let again = start(dir.path());
        assert_eq!(again.startup.tabs.len(), 500);
        again.store.shutdown().unwrap();
    });
}

/// Names and documents with every kind of text are stored as they are, and whatever is
/// typed into the search box is words to look for, never a query in the syntax of FTS5.
#[test]
fn hostile_text_is_stored_as_it_is_and_never_breaks_search() {
    let (_dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let long = "long ".repeat(40_000);
    let hostile = [
        "",
        " ",
        "\0",
        "a\0b",
        "\"",
        "\"\"",
        "a\"b",
        "'; DROP TABLE node; --",
        "NEAR(a b)",
        "a AND b",
        "a OR",
        "NOT",
        "*",
        "a*",
        "^a",
        "-a",
        "name:x",
        "{name url_text}:a",
        "(",
        ")",
        "\\",
        "%_",
        "\u{FEFF}mark",
        "\u{202E}right to left",
        "😀 smile",
        "e\u{301}",
        "ǅ²Ⅷ",
        "\u{10FFFF}",
        "line\r\nbreak\ttab",
        "名前 なまえ",
        "İstanbul ß",
        &long,
    ];
    for text in hostile {
        let place = Place::in_collection(&*c.id);
        let row = store.create_request(place.clone(), text).wait().unwrap();
        assert_eq!(row.name.as_deref(), Some(text));
        let folder = store.create_folder(place, text).wait().unwrap();
        assert_eq!(folder.name.as_deref(), Some(text));

        let mut item = Item::parse(&store.load_node(&*row.id).wait().unwrap().doc).unwrap();
        assert_eq!(item.name().as_deref(), Some(text));
        item.set_url(text).unwrap();
        item.set_description(Some(text));
        store
            .save_node(&*row.id, item.to_json(), 1, None)
            .wait()
            .unwrap();
        let renamed = format!("{text} renamed");
        store
            .rename(ItemId::Node(row.id.clone()), &*renamed)
            .wait()
            .unwrap();
        let stored = Item::parse(&store.load_node(&*row.id).wait().unwrap().doc).unwrap();
        assert_eq!(stored.name().as_deref(), Some(&*renamed));
        assert_eq!(stored.url_text().as_deref(), Some(text));
        assert_eq!(stored.description().as_deref(), Some(text));
        let listed = store.collection_tree(&*c.id).wait().unwrap();
        let line = listed.iter().find(|line| line.id == row.id).unwrap();
        assert_eq!(line.name.as_deref(), Some(&*renamed));
        assert_eq!(line.url.as_deref(), Some(text));

        // As a search text, alone and next to a word that every request here has. A long
        // text that was pasted into the box must not keep storage busy: nothing else is
        // saved while it looks for the answer.
        let started = Instant::now();
        store.search(&*workspace, text, 50).wait().unwrap();
        let took = started.elapsed();
        assert!(took < Duration::from_secs(2), "search took {took:?}");
        let with_word = format!("{text} renamed");
        let hits = store
            .search(&*workspace, &*with_word, 1_000)
            .wait()
            .unwrap();
        if text.len() < 100 {
            assert!(
                hits.iter().any(|hit| hit.node_id == row.id),
                "{text:?} is not found by its own name"
            );
        }
        // In a tab: as its state and as unsaved content.
        let state = Item::new_request("x", text).to_json();
        let tab_id = format!("tab {}", row.id);
        let new_tab = NewTab {
            ui_state: state.clone(),
            ..tab(&tab_id, &workspace, TabKind::Request).showing(&*row.id, 2)
        };
        store.open_tab(new_tab).wait().unwrap();
        store
            .put_draft(draft(&tab_id, &state), Instant::now())
            .unwrap();
    }
    store.flush(Duration::from_secs(5)).unwrap();
    let tabs = open_tabs(&store, &workspace);
    assert_eq!(tabs.len(), hostile.len());
    for (tab, text) in tabs.iter().zip(hostile) {
        let draft = Item::parse(&tab.draft.as_ref().unwrap().doc).unwrap();
        assert_eq!(draft.name().as_deref(), Some(text));
        assert_eq!(tab.ui_state, tab.draft.as_ref().unwrap().doc);
    }
    // Text that is no JSON is not taken as the state of a tab, and nothing is opened.
    let broken = NewTab {
        ui_state: "{".into(),
        ..tab("broken", &workspace, TabKind::Request)
    };
    assert!(store.open_tab(broken).wait().is_err());
    assert_eq!(open_tabs(&store, &workspace).len(), hostile.len());

    // Every single character that counts as a letter or digit can be searched for. The
    // index has its own idea of what a letter is, and no difference may become an error.
    let workspace_id = workspace.clone();
    let searched = store
        .wait(move |s| {
            let mut searched = 0;
            for c in (0..=char::MAX as u32).filter_map(char::from_u32) {
                if c.is_alphanumeric() || c.is_whitespace() || (c as u32) < 0x3000 {
                    api_store::search::find(&s.conn, &workspace_id, &format!("{c} a{c}b {c}*"), 1)?;
                    searched += 1;
                }
            }
            Ok(searched)
        })
        .unwrap();
    assert!(searched > 100_000, "{searched}");
}

/// Folders inside folders, as deep as a file can go (the reader stops at 1,000 levels and
/// a folder takes two). Everything that walks the tree runs on the storage thread, whose
/// stack is small, so nothing may go one call deeper for each folder.
#[test]
fn the_deepest_tree_can_be_used_like_any_other() {
    const DEPTH: usize = 498;
    let mut text = String::from(r#"{"info":{"name":"Deep"},"item":["#);
    for n in 0..DEPTH {
        text.push_str(&format!(r#"{{"name":"folder {n}","item":["#));
    }
    text.push_str(r#"{"name":"bottom","request":{"method":"GET","url":"https://example.com"}}"#);
    text.push_str(&"]}".repeat(DEPTH + 1));

    let dir = common::folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    let store = &running.store;
    let workspace_for_import = workspace.clone();
    let (collection, exported) = store
        .wait(move |s| {
            let id = common::import(&mut s.conn, &workspace_for_import, &text, &common::vault());
            let exported = common::export_plain(&s.conn, &id);
            Ok((id, api_core::json::to_string(&exported)))
        })
        .unwrap();
    assert_eq!(exported.matches(r#""name":"folder "#).count(), DEPTH);
    let rows = store.collection_tree(&*collection).wait().unwrap();
    assert_eq!(rows.len(), DEPTH + 1);
    let id_of = |name: &str| {
        let row = rows.iter().find(|row| row.name.as_deref() == Some(name));
        row.unwrap().id.clone()
    };
    let (top, bottom) = (id_of("folder 0"), id_of("bottom"));
    let deepest = id_of(&format!("folder {}", DEPTH - 1));
    assert_eq!(
        store.load_node(&*bottom).wait().unwrap().trust,
        Trust::Untrusted
    );

    let copy = store.duplicate_node(&*top).wait().unwrap();
    assert_eq!(
        store.collection_tree(&*collection).wait().unwrap().len(),
        2 * (DEPTH + 1)
    );
    let whole = store.duplicate_collection(&*collection).wait().unwrap();
    assert_eq!(
        store.collection_tree(&*whole.id).wait().unwrap().len(),
        2 * (DEPTH + 1)
    );
    // A folder cannot go into what is inside it, however far down.
    let into_itself = store.move_node(&*top, Place::in_folder(&*deepest)).wait();
    assert!(matches!(
        into_itself,
        Err(api_store::StoreError::Invalid(_))
    ));
    store
        .move_node(&*copy.id, Place::in_folder(&*deepest))
        .wait()
        .unwrap();
    store
        .open_tab(tab("deep", &workspace, TabKind::Request).showing(&*bottom, 1))
        .wait()
        .unwrap();
    store.delete(ItemId::Node(top.clone())).wait().unwrap();
    assert_eq!(
        store
            .search(&*workspace, "bottom", 10)
            .wait()
            .unwrap()
            .len(),
        2
    );
    let tabs = open_tabs(store, &workspace);
    assert!(tabs[0].target.as_ref().unwrap().deleted);
    store.restore(ItemId::Node(top)).wait().unwrap();
    assert_eq!(
        store
            .search(&*workspace, "bottom", 10)
            .wait()
            .unwrap()
            .len(),
        4
    );
    store
        .rename(ItemId::Node(bottom.clone()), "renamed")
        .wait()
        .unwrap();
    store
        .delete(ItemId::Collection(collection.clone()))
        .wait()
        .unwrap();
    store
        .restore(ItemId::Collection(collection))
        .wait()
        .unwrap();
    store.session_restored().wait().unwrap();
    store.shutdown().unwrap();
    drop(running);
    let again = start(dir.path());
    assert_eq!(again.startup.sidebar.len(), 2);
    for tree in &again.startup.sidebar {
        assert_eq!(tree.nodes.len(), 2 * (DEPTH + 1));
    }
    again.store.shutdown().unwrap();
}
