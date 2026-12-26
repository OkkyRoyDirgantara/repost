//! Around the page: the empty response panel, the gap between request and
//! response, the right panel with Info, the footer, and what every tab remembers.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use api_app::commands::{self, CommandId, Os};
use api_app::testkit::TestApp;
use api_app::{Message, footer, page_collection, page_request, right_panel, sidebar, tabs};
use api_core::model::Collection;
use api_core::settings::{ResponsePosition, RightView};
use api_store::{ItemId, StoreEvent};
use common::*;
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::{Code, Named};

fn id(text: &'static str) -> Option<Id> {
    Some(Id::from(text))
}

const BOTTOM: &str = "Response Position: Bottom";
const RIGHT: &str = "Response Position: Right";

#[test]
fn the_response_panel_is_empty_until_something_was_sent() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    assert!(app.shows("Response"));
    assert!(app.shows(page_request::NO_RESPONSE));
    assert!(app.shows("Send"));
    // A page of a collection has no response panel.
    let collection = text_in(&mut app, sidebar::TREE, sidebar::NEW_COLLECTION_NAME).unwrap();
    app.h.click(collection.center());
    app.settle();
    assert_eq!(
        active_title(&app).as_deref(),
        Some(sidebar::NEW_COLLECTION_NAME)
    );
    assert!(!app.shows(page_request::NO_RESPONSE));
    assert!(
        app.h
            .bounds(Id::from(page_request::RESPONSE_MENU))
            .is_none()
    );
}

#[test]
fn the_response_lies_below_or_beside_the_request_and_the_choice_stays() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    assert_eq!(app.app().shell.position(), ResponsePosition::Bottom);
    let url = bounds(&mut app, page_request::URL);
    let below = bounds(&mut app, page_request::RESPONSE_MENU);
    assert!(below.y > url.y + url.height + 100.0, "{below:?}");

    // The menu of the panel, with the mouse.
    app.click(page_request::RESPONSE_MENU);
    assert!(app.shows(BOTTOM) && app.shows(RIGHT));
    app.click_text(RIGHT);
    assert!(app.app().shell.response_at_right());
    assert_eq!(
        app.on_disk().settings.ui.response_position,
        ResponsePosition::Right
    );
    // Three panels: breadcrumb and URL over the full width, then request and response
    // side by side.
    let url = bounds(&mut app, page_request::URL);
    let send = bounds(&mut app, page_request::SEND);
    let beside = bounds(&mut app, page_request::RESPONSE_MENU);
    let note = app.h.text_bounds("Query Params").unwrap();
    let sentence = app.h.text_bounds(page_request::NO_RESPONSE).unwrap();
    assert!(send.x + send.width > beside.x, "the URL spans both columns");
    assert!(beside.y < below.y - 100.0, "{beside:?} {below:?}");
    assert!(note.x + note.width < sentence.x, "{note:?} {sentence:?}");
    assert!(note.y > url.y + url.height && sentence.y > url.y + url.height);
    // The focus is back on the button of the menu.
    assert_eq!(app.focused(), id(page_request::RESPONSE_MENU));
    if let Some(dir) = shots() {
        app.render_all(&dir, "response-right");
    }

    // A window that is too narrow for two columns shows the response below; the choice
    // is kept for when there is room again.
    app.resize((960.0, 600.0));
    assert!(!app.app().shell.response_at_right());
    let narrow = bounds(&mut app, page_request::RESPONSE_MENU);
    let url = bounds(&mut app, page_request::URL);
    assert!(narrow.y > url.y + url.height + 60.0, "{narrow:?}");
    assert_eq!(app.app().shell.position(), ResponsePosition::Right);
    app.resize((1_280.0, 800.0));
    assert!(app.app().shell.response_at_right());

    // After a restart it is still at the right.
    let mut app = app.restart();
    assert!(app.app().shell.response_at_right());
    assert!(app.shows(page_request::NO_RESPONSE));

    // With the keys: Enter opens the menu, the arrows go through it, Enter chooses.
    focus(&mut app, page_request::RESPONSE_MENU);
    app.key(Named::Enter);
    assert!(app.shows(BOTTOM));
    // The mark is on the first entry.
    app.key(Named::Enter);
    assert!(!app.app().shell.response_at_right());
    assert_eq!(app.focused(), id(page_request::RESPONSE_MENU));
    assert_eq!(
        app.on_disk().settings.ui.response_position,
        ResponsePosition::Bottom
    );
    app.key(Named::Enter);
    app.key(Named::ArrowDown);
    app.key(Named::Enter);
    assert!(app.app().shell.response_at_right());
    // Escape closes the menu without a choice.
    app.key(Named::Enter);
    app.key(Named::Escape);
    assert!(!app.shows(BOTTOM));
    assert!(app.app().shell.response_at_right());
    assert_eq!(app.focused(), id(page_request::RESPONSE_MENU));
}

#[test]
fn the_gap_between_request_and_response_is_dragged_and_a_double_click_resets_it() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    let start = app.on_disk().settings.ui.layout.split;
    let menu = bounds(&mut app, page_request::RESPONSE_MENU);
    // The gap of 8 px lies above the response panel, whose head is 40 high.
    let gap = point(menu.center_x() - 300.0, menu.center_y() - 20.0 - 4.0);
    drag(&mut app, gap, point(gap.x, gap.y + 120.0));
    let moved = bounds(&mut app, page_request::RESPONSE_MENU);
    assert!((moved.y - menu.y - 120.0).abs() < 2.0, "{menu:?} {moved:?}");
    let split = app.on_disk().settings.ui.layout.split;
    assert!(split.bottom > start.bottom + 0.1, "{split:?}");

    // The size is kept over a restart.
    let mut app = app.restart();
    let again = bounds(&mut app, page_request::RESPONSE_MENU);
    assert!((again.y - moved.y).abs() < 1.0, "{again:?}");

    // A double click on the gap puts it back.
    let gap = point(again.center_x() - 300.0, again.center_y() - 20.0 - 4.0);
    app.h.click(gap);
    app.h.click(gap);
    app.settle();
    let reset = bounds(&mut app, page_request::RESPONSE_MENU);
    assert!((reset.y - menu.y).abs() < 1.0, "{reset:?} {menu:?}");
    assert_eq!(app.on_disk().settings.ui.layout.split.bottom, start.bottom);

    // At the right the gap between the two columns is dragged the same way.
    app.click(page_request::RESPONSE_MENU);
    app.click_text(RIGHT);
    let sentence = app.h.text_bounds(page_request::NO_RESPONSE).unwrap();
    let menu = bounds(&mut app, page_request::RESPONSE_MENU);
    let note = app.h.text_bounds("Query Params").unwrap();
    // Find the gap: the first place right of the request's note where a drag moves
    // the response.
    let mut dragged = false;
    let mut x = note.x + note.width;
    while x < sentence.x {
        drag(
            &mut app,
            point(x, menu.y + 200.0),
            point(x - 80.0, menu.y + 200.0),
        );
        let now = app.h.text_bounds(page_request::NO_RESPONSE).unwrap();
        if (now.x - sentence.x).abs() > 20.0 {
            assert!(now.x < sentence.x, "the response grew to the left");
            dragged = true;
            break;
        }
        x += 4.0;
    }
    assert!(dragged, "a gap between the columns can be dragged");
    let split = app.on_disk().settings.ui.layout.split;
    assert!(split.right < start.right - 0.02, "{split:?}");
}

#[test]
fn info_tells_what_the_item_is_and_where_it_lies() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    let node = app.on_disk().sidebar[0].nodes[0].id.clone();

    // The strip at the right opens the panel.
    click_info(&mut app);
    assert_eq!(app.app().shell.right_view, Some(RightView::Info));
    assert!(app.shows("Info"));
    let fact = |app: &mut TestApp, name: &str, value: &str| {
        let panel = bounds(app, right_panel::CLOSE);
        let heading = app
            .h
            .texts()
            .into_iter()
            .find(|(text, at)| text == name && at.x > panel.x - 300.0 && at.y > panel.y)
            .map(|(_, at)| at);
        let Some(heading) = heading else {
            panic!("Info has no row {name}");
        };
        // The value stands right below its heading.
        let found = app.h.texts().into_iter().any(|(text, at)| {
            text == value
                && (at.x - heading.x).abs() < 2.0
                && at.y > heading.y
                && at.y < heading.y + 30.0
        });
        assert!(found, "{name} is {value}");
    };
    fact(&mut app, "Type", "Request");
    fact(&mut app, "Name", "Get user");
    fact(&mut app, "State", "Saved");
    fact(&mut app, "Location", sidebar::NEW_COLLECTION_NAME);
    fact(&mut app, "ID", &node);
    // The dates come from the store, in the time of this computer.
    let (store, _) = app.other_hand();
    let dates = store.item_dates(ItemId::Node(node.clone())).wait().unwrap();
    fact(
        &mut app,
        "Created",
        &right_panel::date_text(dates.created_ms),
    );
    fact(
        &mut app,
        "Last saved",
        &right_panel::date_text(dates.updated_ms),
    );
    if let Some(dir) = shots() {
        app.render_all(&dir, "info");
    }

    // "Copy ID" puts the id on the clipboard and says so.
    assert!(app.h.clipboard.0.is_none());
    app.click(right_panel::COPY_ID);
    assert_eq!(app.h.clipboard.0.as_deref(), Some(node.as_str()));
    assert_eq!(app.app().toasts.texts(), [right_panel::ID_COPIED]);
    // With the keys.
    app.h.clipboard.0 = None;
    focus(&mut app, right_panel::COPY_ID);
    app.key(Named::Enter);
    assert_eq!(app.h.clipboard.0.as_deref(), Some(node.as_str()));

    // The panel follows the tab: changes, another kind of item, nothing at all.
    type_url(&mut app, "https://example.test/a");
    fact(&mut app, "State", "Unsaved changes");
    app.shortcut('s', Code::KeyS);
    fact(&mut app, "State", "Saved");

    let collection = text_in(&mut app, sidebar::TREE, sidebar::NEW_COLLECTION_NAME).unwrap();
    app.h.click(collection.center());
    app.settle();
    fact(&mut app, "Type", "Collection");
    fact(&mut app, "Name", sidebar::NEW_COLLECTION_NAME);
    fact(&mut app, "Location", right_panel::TOP_LEVEL);

    app.click(tabs::NEW);
    fact(&mut app, "Type", "Request");
    fact(&mut app, "State", "Not saved yet");
    assert!(app.shows(right_panel::NOT_SAVED));
    assert!(app.h.bounds(Id::from(right_panel::COPY_ID)).is_none());

    app.shortcut('w', Code::KeyW);
    app.shortcut('w', Code::KeyW);
    app.shortcut('w', Code::KeyW);
    assert!(titles(&app).is_empty());
    assert!(app.shows("Open an item to see its details."));
}

#[test]
fn the_right_panel_opens_and_closes_from_the_strip_the_footer_and_its_cross() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    let open = |app: &TestApp| app.app().shell.sizes.right_open;
    assert!(!open(&app));

    // The strip, with the keys: it is one stop, Enter chooses.
    focus(&mut app, "strip-0");
    app.key(Named::ArrowDown);
    app.key(Named::ArrowDown);
    app.key(Named::Enter);
    assert!(open(&app));
    assert!(app.on_disk().settings.ui.layout.right.open);
    // The same icon again closes the panel.
    app.key(Named::Enter);
    assert!(!open(&app));

    // The footer, with the mouse and with the keys.
    app.click(footer::TOGGLE_RIGHT);
    assert!(open(&app));
    assert_eq!(app.app().shell.right_view, Some(RightView::Info));
    focus(&mut app, footer::TOGGLE_RIGHT);
    app.key(Named::Enter);
    assert!(!open(&app));
    app.key(Named::Space);
    assert!(open(&app));

    // The cross of the panel.
    app.click(right_panel::CLOSE);
    assert!(!open(&app));
    assert!(!app.on_disk().settings.ui.layout.right.open);
    focus(&mut app, footer::TOGGLE_RIGHT);
    app.key(Named::Enter);
    focus(&mut app, right_panel::CLOSE);
    app.key(Named::Enter);
    assert!(!open(&app));

    // The command, as the View menu and the palette send it, both ways. It is on disk each
    // time, so the next start shows the same.
    let toggle = commands::command(CommandId::ToggleRight);
    assert_eq!(toggle.title(), "Toggle Right Panel");
    assert_eq!(toggle.shortcut_label(Os::CURRENT), None);
    app.send(Message::Command(CommandId::ToggleRight));
    assert!(open(&app));
    assert!(app.shows("Location"));
    assert!(app.on_disk().settings.ui.layout.right.open);
    app.send(Message::Command(CommandId::ToggleRight));
    assert!(!open(&app));
    assert!(!app.on_disk().settings.ui.layout.right.open);
    // The button of the footer says the same words as the menu.
    focus(&mut app, footer::TOGGLE_RIGHT);
    app.key(Named::Tab);
    app.h.key(Named::Tab, Modifiers::SHIFT);
    assert_eq!(app.focused(), Some(Id::from(footer::TOGGLE_RIGHT)));
    assert!(app.shows("Toggle Right Panel"));

    // The sidebar: its button in the footer and the shortcut.
    assert!(app.app().shell.sizes.sidebar_open);
    focus(&mut app, footer::TOGGLE_SIDEBAR);
    app.key(Named::Enter);
    assert!(!app.app().shell.sizes.sidebar_open);
    app.shortcut('\\', Code::Backslash);
    assert!(app.app().shell.sizes.sidebar_open);
}

#[test]
fn the_right_panel_pushes_the_page_aside_or_lies_over_it_by_the_width_of_the_window() {
    let mut app = TestApp::with_size((1_440.0, 900.0));
    saved_requests(&mut app, &["Get user"]);
    let before = bounds(&mut app, page_request::URL);
    click_info(&mut app);
    // Wide: the page gets narrower, nothing is covered.
    let pushed = bounds(&mut app, page_request::URL);
    let close = bounds(&mut app, right_panel::CLOSE);
    assert!(pushed.width < before.width - 200.0, "{before:?} {pushed:?}");
    let send = bounds(&mut app, page_request::SEND);
    assert!(send.x + send.width < close.x - 200.0);

    // Narrow: the page keeps its width and the panel lies over its right part.
    app.resize((1_000.0, 700.0));
    let over = bounds(&mut app, page_request::SEND);
    let close = bounds(&mut app, right_panel::CLOSE);
    assert!(over.x + over.width > close.x, "{over:?} {close:?}");
    app.click(right_panel::CLOSE);
    let alone = bounds(&mut app, page_request::SEND);
    assert_eq!(over, alone, "the page did not move under the panel");
    if let Some(dir) = shots() {
        click_info(&mut app);
        app.render(dir.join("info-over-1000x700"));
    }
}

#[test]
fn every_tab_remembers_how_far_it_was_scrolled() {
    let mut app = TestApp::with_size((960.0, 600.0));
    saved_requests(&mut app, &["First", "Second"]);
    // More parameters than fit: the table scrolls.
    let many: Vec<String> = (0..30).map(|n| format!("p{n}={n}")).collect();
    let address = format!("https://example.test/?{}", many.join("&"));
    for tab in ["First", "Second"] {
        click_tab(&mut app, tab);
        type_url(&mut app, &address);
    }
    let from = app.h.text_bounds("Query Params").unwrap().y + 60.0;
    let to = bounds(&mut app, page_request::RESPONSE_MENU).y - 14.0;
    assert!(to - from > 40.0, "{from} {to}");
    // What the place of the table looks like. The texts that the widgets report do not
    // move with a scroll area, the picture does.
    let look = |app: &mut TestApp| {
        let (pixels, size) = app.h.pixels(1.0);
        let width = size.width as usize;
        let rows = (from as usize + 1)..(to as usize - 1);
        let mut part = Vec::new();
        for y in rows {
            part.extend_from_slice(&pixels[(y * width + 360) * 4..(y * width + 880) * 4]);
        }
        part
    };
    let top = look(&mut app);
    app.h.move_to(point(600.0, (from + to) / 2.0));
    for _ in 0..5 {
        app.h.wheel(-40.0);
    }
    app.settle();
    // Away from the scroll area, so that its bar looks the same in every picture.
    app.h.move_to(point(600.0, 20.0));
    let scrolled = look(&mut app);
    assert!(scrolled != top, "the wheel moved the table");

    // The other tab starts at its own top; back in the first one the page is where it
    // was left. A click, Ctrl+Tab and the arrows of the bar all bring it back the same.
    click_tab(&mut app, "First");
    app.h.move_to(point(600.0, 20.0));
    assert!(look(&mut app) == top, "another tab starts at the top");
    click_tab(&mut app, "Second");
    app.h.move_to(point(600.0, 20.0));
    assert!(look(&mut app) == scrolled, "back after a click");
    key_with(&mut app, Named::Tab, iced::keyboard::Modifiers::CTRL);
    assert!(look(&mut app) == top);
    key_with(&mut app, Named::Tab, iced::keyboard::Modifiers::CTRL);
    assert!(look(&mut app) == scrolled, "back after Ctrl+Tab");
    focus(&mut app, tabs::STRIP);
    app.key(Named::ArrowLeft);
    assert!(look(&mut app) == top);
    app.key(Named::ArrowRight);
    assert!(look(&mut app) == scrolled, "back after the arrow keys");
}

#[test]
fn a_change_on_the_page_of_a_collection_is_kept_like_one_of_a_request() {
    let mut app = TestApp::new();
    saved_requests(&mut app, &["Get user"]);
    open_row(&mut app, sidebar::NEW_COLLECTION_NAME);
    app.click(page_collection::DESCRIPTION);
    app.type_text("Everything about users");
    assert_eq!(dirty(&app), [sidebar::NEW_COLLECTION_NAME]);
    app.wait_for(Duration::from_secs(3), |event| {
        matches!(event, StoreEvent::DraftSaved { .. })
    })
    .unwrap();

    // A kill: the tab and the text come back, and the dot with them.
    let mut after = app.start_as_after_a_kill();
    assert_eq!(
        active_title(&after).as_deref(),
        Some(sidebar::NEW_COLLECTION_NAME)
    );
    assert_eq!(dirty(&after), [sidebar::NEW_COLLECTION_NAME]);
    assert!(after.shows("Everything about users"));
    // Closing asks; Save writes the collection.
    after.shortcut('w', Code::KeyW);
    assert!(after.asks_to_save());
    after.key(Named::Enter);
    assert_eq!(titles(&after), ["Get user"]);
    let disk = after.on_disk();
    let (store, _) = after.other_hand();
    let stored = store
        .load_collection(disk.sidebar[0].collection.id.clone())
        .wait()
        .unwrap();
    let doc = Collection::parse(&stored.doc).unwrap();
    assert_eq!(doc.description().as_deref(), Some("Everything about users"));
    assert!(disk.tabs.iter().all(|tab| tab.draft.is_none()));
}
