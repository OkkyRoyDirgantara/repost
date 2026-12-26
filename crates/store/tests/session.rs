#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Whole starts of the app on a data folder: first start, settings, tabs and what the next
//! start brings back.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use api_core::settings::{
    Key, Layout, ProxyMode, ResponsePosition, RightView, Settings, SidebarView, Theme,
};
use api_store::{
    Draft, NewTab, Place, Position, Running, Start, StoreError, StoreEvent, StoreHandle, TabKind,
    TabRow, Trust, collection, db,
};
use common::{first_workspace, start, tab_ids};

fn stop(running: Running) {
    running.store.shutdown().unwrap();
}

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

fn active(tabs: &[TabRow]) -> Vec<&str> {
    let active = tabs.iter().filter(|tab| tab.is_active);
    active.map(|tab| tab.id.as_str()).collect()
}

#[test]
fn first_start_makes_a_private_folder_and_a_workspace() {
    let parent = common::folder();
    let dir = parent.path().join("not/there/yet");
    let running = start(&dir);
    let startup = &running.startup;
    assert!(startup.first_start);
    let workspace = first_workspace(&running);
    assert_eq!(startup.settings, Settings::default());
    assert!(
        startup.sidebar.is_empty() && startup.tabs.is_empty() && startup.closed_tabs.is_empty()
    );
    assert!(!startup.tabs_held_back);
    assert_eq!(running.folder.path(), dir);

    // Only this user can open the folder, and the working directory for attachments exists.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let files = startup.settings.working_directory(&dir);
        assert_eq!(files, dir.join("files"));
        for folder in [&dir, &files] {
            let mode = std::fs::metadata(folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", folder.display());
        }
    }
    let globals: i64 = running
        .store
        .wait(|s| {
            Ok(s.conn.query_row(
                "SELECT count(*) FROM environment WHERE scope = 'globals'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(globals, 1);

    // A second copy on the same folder gets nothing, and changes nothing.
    assert!(matches!(
        api_store::start(&dir),
        Ok(Start::AlreadyRunning { asked: false })
    ));
    // Once the first copy listens, the second one asks it to show its window.
    let shown = Arc::new(AtomicUsize::new(0));
    let count = shown.clone();
    running
        .folder
        .listen(move || {
            count.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
    for asked in 1..=2 {
        assert!(matches!(
            api_store::start(&dir),
            Ok(Start::AlreadyRunning { asked: true })
        ));
        assert_eq!(shown.load(Ordering::SeqCst), asked);
    }

    // The next start finds what the first one made.
    stop(running);
    let again = start(&dir);
    assert!(!again.startup.first_start);
    assert_eq!(first_workspace(&again), workspace);
    stop(again);
}

#[test]
fn settings_are_saved_and_come_back() {
    let dir = common::folder();
    let running = start(dir.path());
    let store = &running.store;
    let events = store.events();

    let layout = Layout {
        sidebar: api_core::settings::SidebarLayout {
            view: SidebarView::History,
            open: false,
            width: 312.5,
        },
        right: api_core::settings::RightLayout {
            view: Some(RightView::Info),
            open: true,
            width: 400.0,
        },
        ..Layout::default()
    };
    let changed = store
        .update_settings(|settings| {
            settings.ui.theme = Theme::Dark;
            settings.ui.response_position = ResponsePosition::Right;
            settings.request.timeout_ms = 30_000;
            settings.network.proxy.mode = ProxyMode::Off;
        })
        .wait()
        .unwrap();
    assert_eq!(changed.ui.theme, Theme::Dark);
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::SettingsChanged {
            keys: vec![
                Key::RequestTimeoutMs,
                Key::NetworkProxyMode,
                Key::UiTheme,
                Key::UiResponsePosition
            ]
        })
    );
    store.set_layout(layout).wait().unwrap();
    assert_eq!(
        events.try_next(),
        Some(StoreEvent::SettingsChanged {
            keys: vec![Key::UiLayout]
        })
    );
    // Setting what is already there writes nothing and tells nobody.
    store.set_layout(layout).wait().unwrap();
    store
        .update_settings(|settings| settings.ui.theme = Theme::Dark)
        .wait()
        .unwrap();
    assert_eq!(events.try_next(), None);
    let rows = |store: &StoreHandle| -> Vec<(String, String)> {
        store
            .wait(|s| {
                Ok(s.conn
                    .prepare("SELECT key, value FROM setting WHERE key NOT LIKE 'secrets.%' ORDER BY key")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?)
            })
            .unwrap()
    };
    let stored = rows(store);
    let keys: Vec<&str> = stored.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "network.proxy.mode",
            "request.timeoutMs",
            "ui.layout",
            "ui.responsePosition",
            "ui.theme"
        ],
        "only what differs from the first values is stored"
    );
    assert_eq!(stored[1].1, "30000");
    assert_eq!(stored[4].1, r#""dark""#);

    let expected = store.settings().wait().unwrap();
    assert_eq!(expected.ui.layout, layout);
    stop(running);
    let running = start(dir.path());
    assert_eq!(running.startup.settings, expected);

    // A value from a newer version reads as the first value and is left alone.
    running
        .store
        .wait(|s| {
            s.conn.execute_batch(
                r#"UPDATE setting SET value = '"sepia"' WHERE key = 'ui.theme';
                   INSERT INTO setting(key, value) VALUES ('ui.future', '[1]');"#,
            )?;
            Ok(())
        })
        .unwrap();
    let read = running.store.settings().wait().unwrap();
    assert_eq!(read.ui.theme, Theme::System);
    running
        .store
        .update_settings(|settings| settings.request.max_redirects = 3)
        .wait()
        .unwrap();
    let stored = rows(&running.store);
    assert!(stored.contains(&("ui.theme".into(), r#""sepia""#.into())));
    assert!(stored.contains(&("ui.future".into(), "[1]".into())));
    stop(running);
}

#[test]
fn tabs_keep_their_order_and_come_back_after_a_restart() {
    let dir = common::folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    let store = &running.store;
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let first = store
        .create_request(Place::in_collection(&*c.id), "first")
        .wait()
        .unwrap();
    let second = store
        .create_request(Place::in_collection(&*c.id), "second")
        .wait()
        .unwrap();

    store
        .open_tab(tab("saved", &workspace, TabKind::Request).showing(&*first.id, 1))
        .wait()
        .unwrap();
    store
        .open_tab(tab("new", &workspace, TabKind::Request))
        .wait()
        .unwrap();
    let preview = NewTab {
        is_preview: true,
        ..tab("preview", &workspace, TabKind::Request).showing(&*second.id, 1)
    };
    store.open_tab(preview).wait().unwrap();
    let tabs = open_tabs(store, &workspace);
    assert_eq!(tab_ids(&tabs), ["saved", "new", "preview"]);
    assert_eq!(active(&tabs), ["preview"]);
    assert!(tabs[2].is_preview && !tabs[0].is_preview);
    let target = tabs[0].target.as_ref().unwrap();
    assert_eq!(
        (target.name.as_deref(), target.method.as_deref(), target.rev),
        (Some("first"), Some("GET"), 1)
    );
    assert_eq!((target.deleted, target.trust), (false, Trust::Trusted));

    // The next item that is opened takes the place of the preview tab.
    let next = NewTab {
        is_preview: true,
        replaces: Some("preview".into()),
        position: Position::After("saved".into()),
        ..tab("preview 2", &workspace, TabKind::Folder)
    };
    store.open_tab(next).wait().unwrap();
    let tabs = open_tabs(store, &workspace);
    assert_eq!(tab_ids(&tabs), ["saved", "preview 2", "new"]);
    assert_eq!(active(&tabs), ["preview 2"]);
    assert!(store.closed_tabs(&*workspace).wait().unwrap().is_empty());
    // After an edit or a double click it stays.
    store.keep_tab("preview 2").wait().unwrap();
    assert!(!open_tabs(store, &workspace)[1].is_preview);

    // Order, active tab and what the UI wants to remember.
    store.move_tab("new", Position::First).wait().unwrap();
    store
        .move_tab("saved", Position::After("preview 2".into()))
        .wait()
        .unwrap();
    store.activate_tab("new").wait().unwrap();
    store
        .set_tab_ui_state("new", r#"{"section":"headers","scroll":120}"#)
        .wait()
        .unwrap();
    assert!(matches!(
        store.set_tab_ui_state("new", "{not json").wait(),
        Err(StoreError::Json(_))
    ));
    for missing in [
        store.activate_tab("gone").wait(),
        store.keep_tab("gone").wait(),
        store.move_tab("gone", Position::First).wait(),
        store.close_tab("gone", true).wait(),
    ] {
        assert!(matches!(missing, Err(StoreError::NotFound("tab"))));
    }

    // Unsaved content: a request that was never saved, and an edited saved one.
    let new_doc =
        r#"{"name":"Untitled Request","request":{"method":"POST","url":"https://a.example/new"}}"#;
    let edited = store
        .load_node(&*first.id)
        .wait()
        .unwrap()
        .doc
        .replace("first", "first, edited");
    store
        .put_draft(draft("new", new_doc), Instant::now())
        .unwrap();
    store
        .put_draft(draft("saved", &edited), Instant::now())
        .unwrap();
    store.session_restored().wait().unwrap();

    // Quit and start again.
    let before = store.session().wait().unwrap();
    assert_eq!(tab_ids(&before.tabs), ["new", "preview 2", "saved"]);
    stop(running);
    let running = start(dir.path());
    let startup = &running.startup;
    assert!(!startup.first_start && !startup.tabs_held_back);
    assert_eq!(startup, &before, "the next start shows what was there");
    assert_eq!(active(&startup.tabs), ["new"]);
    assert_eq!(
        startup.tabs[0].ui_state,
        r#"{"section":"headers","scroll":120}"#
    );
    assert_eq!(startup.tabs[0].draft.as_ref().unwrap().doc, new_doc);
    assert_eq!(
        (
            startup.tabs[0].target_id.as_deref(),
            &startup.tabs[0].target
        ),
        (None, &None)
    );
    assert_eq!(startup.tabs[2].draft.as_ref().unwrap().doc, edited);
    assert_eq!(startup.tabs[2].base_rev, Some(1));
    assert_eq!(startup.sidebar[0].nodes.len(), 2);
    stop(running);
}

#[test]
fn closed_tabs_can_be_opened_again() {
    let (_dir, store, workspace) = common::store();
    let c = store.create_collection(&*workspace, "C").wait().unwrap();
    let r = store
        .create_request(Place::in_collection(&*c.id), "r")
        .wait()
        .unwrap();
    let showing = |id: &str| tab(id, &workspace, TabKind::Request).showing(&*r.id, 1);
    let closed = || store.closed_tabs(&*workspace).wait().unwrap();

    // "Don't save": the content is gone, the tab can still be opened again.
    store.open_tab(showing("a")).wait().unwrap();
    store.open_tab(showing("b")).wait().unwrap();
    store
        .put_draft(draft("a", r#"{"name":"edited"}"#), Instant::now())
        .unwrap();
    store.close_tab("a", false).wait().unwrap();
    assert_eq!(tab_ids(&open_tabs(&store, &workspace)), ["b"]);
    assert_eq!(tab_ids(&closed()), ["a"]);
    assert_eq!(closed()[0].draft, None);
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(
        closed()[0].draft,
        None,
        "a draft that was waiting must not be written later"
    );
    let reopened = store.reopen_tab("a", true).wait().unwrap();
    assert!(reopened.is_active && reopened.closed_at.is_none());
    let tabs = open_tabs(&store, &workspace);
    assert_eq!((tab_ids(&tabs), active(&tabs)), (vec!["b", "a"], vec!["a"]));

    // Closed with its content kept, although that was typed only a moment ago.
    store
        .put_draft(draft("b", r#"{"name":"kept"}"#), Instant::now())
        .unwrap();
    store.close_tab("b", true).wait().unwrap();
    assert_eq!(
        closed()[0].draft.as_ref().unwrap().doc,
        r#"{"name":"kept"}"#
    );
    let reopened = store.reopen_tab("b", false).wait().unwrap();
    assert_eq!(reopened.draft.unwrap().doc, r#"{"name":"kept"}"#);
    assert_eq!(active(&open_tabs(&store, &workspace)), ["a"]);

    // A request that was never saved and is closed without saving leaves nothing.
    store
        .open_tab(tab("never saved", &workspace, TabKind::Request))
        .wait()
        .unwrap();
    store
        .put_draft(draft("never saved", "{}"), Instant::now())
        .unwrap();
    store.close_tab("never saved", false).wait().unwrap();
    assert!(closed().is_empty());

    // The list keeps the 20 newest, and every older tab that still has unsaved content.
    store.close_tab("b", true).wait().unwrap();
    for n in 0..25 {
        let id = format!("t{n:02}");
        store.open_tab(showing(&id)).wait().unwrap();
        store.close_tab(&*id, false).wait().unwrap();
        // The time of closing is in milliseconds; the order must be clear.
        std::thread::sleep(Duration::from_millis(2));
    }
    let list = closed();
    let ids = tab_ids(&list);
    assert_eq!(ids.len(), 21);
    assert_eq!((ids[0], ids[19], ids[20]), ("t24", "t05", "b"));
    assert!(list[20].draft.is_some());
}

/// Architecture section 13: when a start does not get as far as showing the tabs twice
/// in a row, the next one leaves them closed. Their content stays.
#[test]
fn after_two_starts_that_did_not_finish_the_tabs_are_held_back() {
    let dir = common::folder();
    let running = start(dir.path());
    let workspace = first_workspace(&running);
    for id in ["one", "two"] {
        running
            .store
            .open_tab(tab(id, &workspace, TabKind::Request))
            .wait()
            .unwrap();
        running
            .store
            .put_draft(draft(id, &format!(r#"{{"name":"{id}"}}"#)), Instant::now())
            .unwrap();
    }
    running.store.session_restored().wait().unwrap();
    stop(running);

    // Starts that report back never count.
    for _ in 0..3 {
        let running = start(dir.path());
        assert_eq!(tab_ids(&running.startup.tabs), ["one", "two"]);
        running.store.session_restored().wait().unwrap();
        stop(running);
    }
    // Two that end before the tabs are on the screen.
    for _ in 0..2 {
        let running = start(dir.path());
        assert!(!running.startup.tabs_held_back);
        assert_eq!(tab_ids(&running.startup.tabs), ["one", "two"]);
        stop(running);
    }
    let running = start(dir.path());
    assert!(running.startup.tabs_held_back);
    assert!(running.startup.tabs.is_empty());
    let closed = &running.startup.closed_tabs;
    assert_eq!(closed.len(), 2);
    assert!(closed.iter().all(|tab| tab.draft.is_some()));
    // Nothing is lost: the user opens them from the list of tabs.
    let back = running.store.reopen_tab("two", true).wait().unwrap();
    assert_eq!(back.draft.unwrap().doc, r#"{"name":"two"}"#);
    running.store.session_restored().wait().unwrap();
    stop(running);

    let running = start(dir.path());
    assert!(!running.startup.tabs_held_back);
    assert_eq!(tab_ids(&running.startup.tabs), ["two"]);
    assert_eq!(tab_ids(&running.startup.closed_tabs), ["one"]);
    stop(running);
}

#[test]
fn the_active_workspace_is_the_one_that_was_chosen() {
    let dir = common::folder();
    let running = start(dir.path());
    let first = first_workspace(&running);
    let store = &running.store;
    store
        .create_collection(&*first, "In the first")
        .wait()
        .unwrap();
    store
        .open_tab(tab("first tab", &first, TabKind::Request))
        .wait()
        .unwrap();
    let second: String = store
        .wait(|s| {
            let tx = s.conn.transaction()?;
            let id = collection::create_workspace(&tx, "Second")?;
            tx.commit()?;
            Ok(id)
        })
        .unwrap();
    store
        .create_collection(&*second, "In the second")
        .wait()
        .unwrap();
    store
        .open_tab(tab("second tab", &second, TabKind::Request))
        .wait()
        .unwrap();
    // Each workspace has an active tab of its own.
    assert_eq!(active(&open_tabs(store, &first)), ["first tab"]);
    assert_eq!(active(&open_tabs(store, &second)), ["second tab"]);

    let chosen = second.clone();
    store
        .update_settings(move |settings| settings.ui.active_workspace_id = Some(chosen))
        .wait()
        .unwrap();
    let session = store.session().wait().unwrap();
    assert_eq!(session.workspace_id, second);
    assert_eq!(session.sidebar[0].collection.name, "In the second");
    assert_eq!(tab_ids(&session.tabs), ["second tab"]);
    assert_eq!(session.workspaces.len(), 2);
    store.session_restored().wait().unwrap();
    stop(running);
    let running = start(dir.path());
    assert_eq!(running.startup.workspace_id, second);

    // A workspace that is gone: the first one is shown.
    running
        .store
        .update_settings(|settings| settings.ui.active_workspace_id = Some("gone".into()))
        .wait()
        .unwrap();
    assert_eq!(running.store.session().wait().unwrap().workspace_id, first);
    stop(running);
    let conn = db::open(dir.path()).unwrap();
    assert_eq!(db::integrity_problems(&conn).unwrap(), Vec::<String>::new());
}
