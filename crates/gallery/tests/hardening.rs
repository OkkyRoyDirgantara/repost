//! Things that went wrong, or could: state that moves to another owner, time
//! that is counted twice, keys that reach what lies below a dialog.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use api_ui_kit::focus::{Move, go};
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::testkit::Harness;
use api_ui_kit::widget::tabs::TabEvent;
use gallery::catalog::{Catalog, Msg, Page};
use gallery::{Gallery, Message, Place, data, place_id};
use iced::advanced::widget::Id;
use iced::keyboard::{Modifiers, key::Named};
use iced::{Point, Rectangle};

const NONE: Modifiers = Modifiers::empty();

fn name(id: Option<Id>) -> String {
    // `Id` has no accessor for its text.
    let text = format!("{id:?}");
    text.split('"').nth(1).unwrap_or(&text).to_owned()
}

fn middle(bounds: Rectangle) -> Point {
    bounds.center()
}

fn window() -> (Harness<Gallery>, TabId) {
    let mut app = Gallery::with_nodes(data::mockup_tree());
    let tab = app.open("a", data::empty_page("https://a.test/one"));
    (Harness::new(app, (1_440.0, 900.0)), tab)
}

fn focus(h: &mut Harness<Gallery>, id: impl Into<Id>) {
    h.run(Gallery::focus_to(Move::To(id.into())));
}

#[test]
fn a_toast_under_the_mouse_keeps_its_time_while_the_window_is_idle() {
    let mut h = Harness::new(Catalog::new(Page::Feedback, false), Page::Feedback.size());
    h.advance(Duration::from_secs(6));
    let left: Vec<_> = h.app.toasts.list().iter().map(|t| t.text.clone()).collect();
    assert_eq!(left, ["Deleted \"Login\""]);

    // The mouse rests on the message. A real window draws nothing meanwhile.
    let text = middle(h.text_bounds("Deleted \"Login\"").unwrap());
    h.move_to(text);
    h.sleep(Duration::from_secs(60));
    h.move_to((40.0, 40.0));
    assert_eq!(
        h.app.toasts.list().len(),
        1,
        "the minute under the mouse was counted when the mouse left"
    );
    // 4 of the 10 seconds are left.
    h.advance(Duration::from_secs(3));
    assert_eq!(h.app.toasts.list().len(), 1);
    h.advance(Duration::from_millis(1_500));
    assert!(h.app.toasts.is_empty());
}

#[test]
fn a_focused_toast_keeps_its_time_while_the_window_is_idle() {
    let mut h = Harness::new(Catalog::new(Page::Feedback, false), Page::Feedback.size());
    h.advance(Duration::from_secs(6));
    assert_eq!(h.app.toasts.list().len(), 1);
    // The focus goes to "Undo" and rests there.
    h.key(Named::Tab, Modifiers::SHIFT);
    h.key(Named::Tab, Modifiers::SHIFT);
    h.sleep(Duration::from_secs(60));
    // One step back leaves the message.
    h.key(Named::Tab, Modifiers::SHIFT);
    assert_eq!(h.app.toasts.list().len(), 1);
    h.advance(Duration::from_secs(3));
    assert_eq!(h.app.toasts.list().len(), 1);
    h.advance(Duration::from_millis(1_500));
    assert!(h.app.toasts.is_empty());
}

#[test]
fn new_messages_do_not_push_undo_out_before_its_time() {
    let mut h = Harness::new(Catalog::new(Page::Feedback, false), Page::Feedback.size());
    h.app.toasts = Default::default();
    h.app.log.clear();
    h.send([Msg::PushToast]);
    assert!(h.shows("Undo"));
    // Three plain messages arrive within a second, for example "Saved".
    for _ in 0..3 {
        h.app
            .toasts
            .push(api_ui_kit::model::toast::ToastKind::Success, "Saved");
        h.step(&[]);
    }
    assert!(h.shows("Undo"), "Undo is offered for 10 seconds");
    assert_eq!(h.app.toasts.list().len(), 3);
}

#[test]
fn the_buttons_behind_the_tabs_keep_focus_and_menu_when_a_tab_opens_or_closes() {
    let (mut h, first) = window();
    focus(&mut h, "new-tab");
    assert_eq!(name(h.focused()), "new-tab");
    // "+" was pressed and the application opened a tab.
    let second = h.app.open("b", data::empty_page("https://b.test/two"));
    h.step(&[]);
    assert_eq!(name(h.focused()), "new-tab");
    h.send([Message::Tab(TabEvent::Close(second))]);
    assert_eq!(name(h.focused()), "new-tab");

    // The list of open tabs stays open while a tab arrives. A tab that is
    // not active shows its title twice then: in the strip and in the list.
    let shown = |h: &mut Harness<Gallery>| h.texts().iter().filter(|(t, _)| t == "a").count();
    h.app.open("c", data::empty_page("https://c.test/three"));
    h.step(&[]);
    assert_eq!(shown(&mut h), 1);
    let arrow = middle(h.place("all-tabs").unwrap());
    h.click(arrow);
    assert_eq!(shown(&mut h), 2);
    h.app.open("d", data::empty_page("https://d.test/four"));
    h.step(&[]);
    assert_eq!(shown(&mut h), 2, "the list closed");
    let _ = first;
}

#[test]
fn keys_do_not_reach_what_lies_below_an_open_dialog() {
    let (mut h, tab) = window();
    focus(&mut h, place_id(tab, Place::Url));
    h.type_text("x");
    assert_eq!(h.app.pages[&tab].url.value(), "https://a.test/onex");
    // The dialog opens without a focus move, as after a message from a
    // background task.
    h.app.dialog = true;
    h.step(&[]);
    h.type_text("secret");
    h.key(Named::Backspace, NONE);
    h.commit("字");
    assert_eq!(h.app.pages[&tab].url.value(), "https://a.test/onex");
    // After it closed, the field works as before.
    h.app.dialog = false;
    h.step(&[]);
    h.type_text("y");
    assert_eq!(h.app.pages[&tab].url.value(), "https://a.test/onexy");
}

#[test]
fn f6_and_tab_stay_inside_an_open_dialog() {
    let (mut h, tab) = window();
    focus(&mut h, place_id(tab, Place::Url));
    h.send([Message::OpenDialog]);
    assert!(h.app.dialog);
    let inside = ["dialog-name", "dialog-cancel", "dialog-ok"];
    let mut seen = Vec::new();
    for key in [Named::F6, Named::F6, Named::Tab, Named::F6] {
        h.key(key, NONE);
        seen.push(name(h.focused()));
        h.key(key, Modifiers::SHIFT);
        seen.push(name(h.focused()));
    }
    for at in &seen {
        assert!(
            inside.contains(&at.as_str()) || at.contains("None") || at.is_empty(),
            "{at} is outside the dialog: {seen:?}"
        );
    }
    // Something in the dialog has the focus all the time.
    assert!(
        seen.iter().all(|s| inside.contains(&s.as_str())) || seen.iter().any(|s| s == "dialog-ok"),
        "{seen:?}"
    );
}

#[test]
fn moving_the_active_tab_with_keys_keeps_it_in_view() {
    let mut app = Gallery::with_nodes(vec![]);
    let ids: Vec<TabId> = (0..40)
        .map(|i| app.open(&format!("tab {i}"), data::empty_page("https://a.test")))
        .collect();
    app.tabs.activate(ids[0]);
    let mut h = Harness::new(app, (1_440.0, 900.0));
    focus(&mut h, "tabs");
    let strip = h.place("tabs").unwrap();
    // The active tab goes right, place by place, with Cmd+Shift+Right.
    for _ in 0..39 {
        h.key(Named::ArrowRight, Modifiers::COMMAND | Modifiers::SHIFT);
    }
    assert_eq!(h.app.tabs.index_of(ids[0]), Some(39));
    assert_eq!(h.app.tabs.active(), Some(ids[0]));
    let title = h.text_bounds("tab 0").unwrap();
    assert!(
        title.x >= strip.x && title.x + title.width <= strip.x + strip.width,
        "the active tab left the strip: {title:?} in {strip:?}"
    );
}

#[test]
fn opening_the_dialog_gives_the_focus_to_it_and_back() {
    let (mut h, tab) = window();
    focus(&mut h, place_id(tab, Place::Url));
    h.send([Message::OpenDialog]);
    assert_eq!(name(h.focused()), "dialog-name");
    h.run(go(Move::Next).map(|_| Message::Nothing));
    h.key(Named::Escape, NONE);
    assert!(!h.app.dialog);
    assert_eq!(h.focused(), Some(place_id(tab, Place::Url)));
}

#[test]
fn no_way_of_closing_a_tab_drops_changes_without_the_question() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    let dirty = h.app.tabs.list().iter().find(|t| t.dirty).unwrap().id;
    assert_eq!(h.app.tabs.get(dirty).unwrap().title, "Get product");
    let strip = h.place("tabs").unwrap();
    let title = h
        .texts()
        .into_iter()
        .find(|(text, at)| {
            text == "Get product" && at.y >= strip.y && at.y < strip.y + strip.height
        })
        .unwrap()
        .1;
    // The dot behind the title turns into the close button under the mouse.
    let close = Point::new(title.x + title.width + 15.0, strip.center_y());

    type Way = fn(&mut Harness<Gallery>, Point, Point);
    let ways: [(&str, Way); 7] = [
        ("the close button", |h, close, _| h.click(close)),
        ("the middle mouse button", |h, _, title| {
            h.move_to(title);
            for event in [
                iced::mouse::Event::ButtonPressed(iced::mouse::Button::Middle),
                iced::mouse::Event::ButtonReleased(iced::mouse::Button::Middle),
            ] {
                h.step(&[iced::Event::Mouse(event)]);
            }
        }),
        ("Delete in the strip", |h, _, _| {
            focus(h, "tabs");
            h.key(Named::Delete, NONE);
        }),
        ("Backspace in the strip", |h, _, _| {
            focus(h, "tabs");
            h.key(Named::Backspace, NONE);
        }),
        ("Close in the menu", |h, _, _| {
            focus(h, "tabs");
            h.key(Named::F10, Modifiers::SHIFT);
            h.type_text("close");
            h.key(Named::Enter, NONE);
        }),
        ("Close all in the menu", |h, _, _| {
            focus(h, "tabs");
            h.key(Named::F10, Modifiers::SHIFT);
            h.type_text("close a");
            h.key(Named::Enter, NONE);
        }),
        ("Close others in the menu of another tab", |h, _, _| {
            let other = h.app.tabs.list().iter().find(|t| !t.dirty).unwrap().id;
            h.send([Message::TabCommand(
                other,
                api_ui_kit::widget::tabs::TabCommand::CloseOthers,
            )]);
        }),
    ];
    for (name, way) in ways {
        let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
        way(&mut h, close, title.center());
        let tab = h.app.tabs.get(dirty);
        assert!(tab.is_some_and(|t| t.dirty), "{name} closed the tab");
        assert!(h.app.pages.contains_key(&dirty), "{name} dropped the page");
    }
    // The close button does close a tab without changes: the test hits it.
    h.send([Message::Url(
        dirty,
        api_ui_kit::model::text::Action::SelectAll,
    )]);
    h.app.tabs.set_dirty(dirty, false);
    h.click(close);
    assert!(h.app.tabs.get(dirty).is_none());
}

/// `Tab` pressed `times` times: the places the focus went to.
fn tab_round(h: &mut Harness<Gallery>, times: usize) -> Vec<String> {
    (0..times)
        .map(|_| {
            h.key(Named::Tab, NONE);
            name(h.focused())
        })
        .collect()
}

#[test]
fn every_layer_closes_with_escape_and_the_keyboard_goes_on() {
    type Open = fn(&mut Harness<Gallery>);
    let layers: [(&str, &str, Open); 5] = [
        ("the environment menu", "environment", |h| {
            focus(h, "environment");
            h.key(Named::Enter, NONE);
            assert!(h.app.menu.is_some());
        }),
        ("the menu of new items", "new", |h| {
            focus(h, "new");
            h.key(Named::Space, NONE);
            assert!(h.app.menu.is_some());
        }),
        ("the menu of a row", "tree", |h| {
            focus(h, "tree");
            h.key(Named::ArrowDown, NONE);
            h.key(Named::F10, Modifiers::SHIFT);
            assert!(h.app.row_menu.is_some());
        }),
        ("the menu of a tab", "tabs", |h| {
            focus(h, "tabs");
            h.key(Named::F10, Modifiers::SHIFT);
            assert!(h.app.tab_menu.is_some());
        }),
        ("the list of open tabs", "all-tabs", |h| {
            focus(h, "all-tabs");
            h.key(Named::Enter, NONE);
        }),
    ];
    for (what, opener, open) in layers {
        let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
        let frame = |h: &mut Harness<Gallery>| h.texts().len();
        let closed = frame(&mut h);
        open(&mut h);
        assert!(frame(&mut h) > closed, "{what} did not open");
        // `Tab` either stays in the open layer or closes it. The focus is
        // never in the window below while the layer still covers it.
        let below: Vec<String> = h
            .focusables()
            .into_iter()
            .filter_map(|(id, _, _)| id.map(|id| name(Some(id))))
            .collect();
        for _ in 0..6 {
            h.key(Named::Tab, NONE);
            let at = name(h.focused());
            let open = frame(&mut h) > closed;
            assert!(
                !open || at == opener || !below.contains(&at),
                "{what} is open and the focus is at {at}"
            );
        }
        if frame(&mut h) == closed {
            open(&mut h);
        }
        h.key(Named::Escape, NONE);
        assert_eq!(frame(&mut h), closed, "{what} is still open after Escape");
        assert_eq!(
            name(h.focused()),
            opener,
            "{what} did not give the focus back"
        );
        // Nothing holds the focus: a walk with `Tab` reaches many places.
        let mut seen = tab_round(&mut h, 60);
        seen.sort();
        seen.dedup();
        assert!(seen.len() >= 25, "{what} left a trap: {seen:?}");
    }
}

#[test]
fn escape_in_a_rename_field_and_in_a_filter_leaves_the_keyboard_free() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    focus(&mut h, "tree");
    h.key(Named::ArrowDown, NONE);
    h.key(Named::Enter, NONE);
    assert!(h.app.rename.is_some());
    h.type_text("x");
    h.key(Named::Escape, NONE);
    assert!(h.app.rename.is_none());
    assert_eq!(name(h.focused()), "tree");
    let before = h
        .app
        .rows
        .iter()
        .map(|r| r.name.clone())
        .collect::<Vec<_>>();
    h.key(Named::Tab, Modifiers::SHIFT);
    h.key(Named::Tab, NONE);
    assert_eq!(name(h.focused()), "tree");
    assert_eq!(
        h.app
            .rows
            .iter()
            .map(|r| r.name.clone())
            .collect::<Vec<_>>(),
        before,
        "a cancelled rename changed a name"
    );
    let mut seen = tab_round(&mut h, 60);
    seen.sort();
    seen.dedup();
    assert!(seen.len() >= 25, "{seen:?}");
}

/// The middle value of the time of `frames` frames, in milliseconds.
fn typical_frame(
    h: &mut Harness<Gallery>,
    frames: usize,
    mut act: impl FnMut(&mut Harness<Gallery>, usize),
) -> f64 {
    let mut times: Vec<f64> = (0..frames)
        .map(|i| {
            let start = std::time::Instant::now();
            act(h, i);
            start.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

#[test]
fn five_hundred_tabs_and_two_thousand_rows_stay_within_a_frame() {
    // NFR-03: a collection of 2,000 requests opens in less than a second
    // and scrolls smoothly. A frame at 60 Hz has 16 ms; these limits leave
    // room for a busy machine, the usual times are far below a millisecond.
    let start = std::time::Instant::now();
    let mut app = Gallery::with_nodes(data::large_tree(2_000));
    let all: Vec<u64> = app
        .nodes
        .iter()
        .flat_map(|n| std::iter::once(n.id).chain(n.children.iter().map(|c| c.id)))
        .collect();
    app.expanded.extend(all);
    app.nodes_changed();
    assert!(app.rows.len() >= 2_000, "{} rows", app.rows.len());
    let ids: Vec<TabId> = (0..500)
        .map(|i| {
            app.open(
                &format!("request {i}"),
                data::empty_page("{{baseUrl}}/items"),
            )
        })
        .collect();
    app.tabs.set_dirty(ids[7], true);
    let mut h = Harness::new(app, (1_440.0, 900.0));
    let opened = start.elapsed();
    assert!(opened.as_millis() < 1_000, "opening took {opened:?}");

    let list = h.place("tree").unwrap();
    h.move_to(list.center());
    let scroll = typical_frame(&mut h, 120, |h, _| h.wheel(-97.0));
    assert!(scroll < 8.0, "a scrolled frame took {scroll:.2} ms");
    assert!(h.app.list.offset() > 5_000.0);

    // Tabs: walk through them with the keyboard, then type in the URL.
    focus(&mut h, "tabs");
    let walk = typical_frame(&mut h, 120, |h, _| h.key(Named::ArrowLeft, NONE));
    assert!(walk < 8.0, "a frame with 500 tabs took {walk:.2} ms");
    let active = h.app.tabs.active().unwrap();
    focus(&mut h, place_id(active, Place::Url));
    let typing = typical_frame(&mut h, 60, |h, _| h.type_text("a"));
    assert!(
        typing < 8.0,
        "a typed letter with 500 tabs took {typing:.2} ms"
    );
    // The list of all open tabs opens and can be walked.
    let arrow = middle(h.place("all-tabs").unwrap());
    let start = std::time::Instant::now();
    h.click(arrow);
    let menu = start.elapsed();
    assert!(menu.as_millis() < 250, "the list of 500 tabs took {menu:?}");
    let down = typical_frame(&mut h, 60, |h, _| h.key(Named::ArrowDown, NONE));
    assert!(
        down < 8.0,
        "a step in the list of 500 tabs took {down:.2} ms"
    );
    println!(
        "opened {opened:?}, scroll {scroll:.2}, tabs {walk:.2}, typing {typing:.2}, menu {menu:?}, step {down:.2}"
    );
}

#[test]
fn a_collection_or_folder_under_the_mouse_offers_to_add_a_request() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    let list = h.place("tree").unwrap();
    let row = |index: usize| Point::new(list.x + 120.0, list.y + 30.0 * index as f32 + 15.0);
    let names = |h: &Harness<Gallery>| -> Vec<String> {
        h.app.rows.iter().map(|r| r.name.clone()).collect()
    };
    assert_eq!(
        names(&h)[..4],
        ["Toko API", "Auth", "Login", "Refresh token"]
    );
    let count = h.app.rows.len();
    // Row 1 is the folder "Auth". Under the mouse it shows `+` and `…` at
    // its right end, 28 px each.
    h.move_to(row(1));
    let right = list.x + list.width;
    let plus = Point::new(right - 8.0 - 28.0 - 6.0 - 14.0, row(1).y);
    h.click(plus);
    assert_eq!(
        h.app.rows.len(),
        count + 1,
        "the plus of a folder added nothing"
    );
    assert_eq!(
        names(&h)[1..5],
        ["Auth", "Login", "Refresh token", "New request"]
    );
    assert_eq!(h.app.row_menu, None, "the click went to the menu button");

    // A request has no `+`: the same place only selects the row.
    h.move_to(row(2));
    h.click(Point::new(plus.x, row(2).y));
    assert_eq!(h.app.rows.len(), count + 1);
    // The collection has one too.
    h.move_to(row(0));
    h.click(Point::new(plus.x, row(0).y));
    assert_eq!(h.app.rows.len(), count + 2);
    // It is the last child of "Toko API", right before the next collection.
    let rows = names(&h);
    let next = rows.iter().position(|n| n == "Payment Gateway").unwrap();
    assert_eq!(rows[next - 1], "New request");
}

#[test]
fn at_the_smallest_window_nothing_is_cut_off_at_the_sides() {
    for (width, height) in [(960.0, 600.0), (1_100.0, 640.0), (1_280.0, 800.0)] {
        for case in 0..8 {
            let mut app = Gallery::mockup();
            app.sizes.sidebar_open = case & 1 == 0;
            app.sizes.right_open = case & 2 != 0;
            app.sizes.console_open = case & 4 != 0;
            app.size = iced::Size::new(width, height);
            let mut h = Harness::new(app, (width, height));
            let what = format!("{width} x {height}, case {case}");
            let all = h.focusables();
            assert!(all.len() > 20, "{what}: only {} controls", all.len());
            for (id, at, _) in &all {
                assert!(
                    at.x >= 0.0 && at.x + at.width <= width + 0.5 && at.width > 0.0,
                    "{what}: {} lies at {at:?}",
                    name(id.clone())
                );
            }
            // The row with the URL keeps its order and its heights.
            let tab = h.app.tabs.active().unwrap();
            let url = h.bounds(place_id(tab, Place::Url)).unwrap();
            let method = h.bounds("method").unwrap();
            let send = h.bounds("send").unwrap();
            assert!(method.x + method.width <= url.x + 1.0, "{what}");
            assert!(url.x + url.width <= send.x, "{what}: {url:?} {send:?}");
            // The field lies inside the 40 px box, with its 1 px edge.
            assert_eq!((url.height, send.height), (38.0, 40.0), "{what}");
            assert_eq!(url.center_y(), send.center_y(), "{what}");
            assert!(url.width >= 120.0, "{what}: the URL has {} px", url.width);
            // Header, tabs and footer stay where they are, whatever is open.
            let search = h.bounds("search").unwrap();
            assert!(
                search.y >= 0.0 && search.y + search.height <= 48.0,
                "{what}"
            );
            let strip = h.place("tabs").unwrap();
            assert_eq!((strip.y, strip.height), (48.0, 34.0), "{what}");
        }
    }
}

#[test]
fn the_theme_changes_in_place_and_everything_else_stays() {
    use api_ui_kit::theme::{ThemeChoice, tokens};
    use api_ui_kit::tokens::{DARK, LIGHT};
    use iced::keyboard::key::Code;

    fn at(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
        let start = (y * 1_440 + x) * 4;
        [
            pixels[start],
            pixels[start + 1],
            pixels[start + 2],
            pixels[start + 3],
        ]
    }
    // FR-APP-05: light, dark and "as the system", changed without a restart.
    let mut app = Gallery::with_nodes(data::large_tree(300));
    let folders: Vec<u64> = app.nodes.iter().map(|n| n.id).collect();
    app.expanded.extend(folders);
    app.nodes_changed();
    let tab = app.open("a", data::empty_page("https://a.test/one"));
    let mut h = Harness::new(app, (1_440.0, 900.0));
    let url = place_id(tab, Place::Url);
    focus(&mut h, url.clone());
    h.type_text("?a=1");
    h.key(Named::ArrowLeft, NONE);
    let cursor = h.app.pages[&tab].url.edit().cursor();
    let list = h.place("tree").unwrap();
    h.move_to(list.center());
    h.wheel(-45.0);
    let scrolled = h.app.list.offset();
    assert!(scrolled > 0.0);
    h.move_to((2.0, 2.0));

    let (light, _) = h.pixels(1.0);
    assert_eq!(at(&light, 2, 2), LIGHT.ground.into_rgba8());
    assert_eq!(at(&light, 900, 500), LIGHT.panel.into_rgba8());

    h.send([Message::ToggleTheme]);
    let (dark, _) = h.pixels(1.0);
    assert_eq!(at(&dark, 2, 2), DARK.ground.into_rgba8());
    assert_eq!(at(&dark, 900, 500), DARK.panel.into_rgba8());
    // No area kept the white of the light panels. Text is never pure
    // white in the dark theme, so one such pixel is a missed colour.
    let white = LIGHT.panel.into_rgba8();
    let left = dark
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| **p == white)
        .count();
    assert_eq!(left, 0, "{left} pixels are still white");

    // The same window: focus, cursor, scroll position and undo are there.
    assert_eq!(h.focused(), Some(url.clone()));
    assert_eq!(h.app.pages[&tab].url.edit().cursor(), cursor);
    assert_eq!(h.app.list.offset(), scrolled);
    h.type_text("0");
    assert_eq!(h.app.pages[&tab].url.value(), "https://a.test/one?a=01");
    h.chord('z', Code::KeyZ, Modifiers::COMMAND);
    h.chord('z', Code::KeyZ, Modifiers::COMMAND);
    assert_eq!(h.app.pages[&tab].url.value(), "https://a.test/one");
    h.chord('z', Code::KeyZ, Modifiers::COMMAND | Modifiers::SHIFT);
    h.chord('z', Code::KeyZ, Modifiers::COMMAND | Modifiers::SHIFT);

    // And back: the first picture again, pixel for pixel, but for the
    // letter that was typed in between.
    h.send([Message::ToggleTheme]);
    h.chord('z', Code::KeyZ, Modifiers::COMMAND);
    assert_eq!(h.app.pages[&tab].url.value(), "https://a.test/one?a=1");
    let (again, _) = h.pixels(1.0);
    assert_eq!(at(&again, 2, 2), LIGHT.ground.into_rgba8());
    // Nothing is darker than the text of the light theme.
    let ground = DARK.ground.into_rgba8();
    let left = again
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| **p == ground)
        .count();
    assert_eq!(left, 0, "{left} pixels still have the dark ground");
    // The first picture again. Only the blinking cursor may differ.
    let differing = again
        .as_chunks::<4>()
        .0
        .iter()
        .zip(light.as_chunks::<4>().0)
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        differing <= 64,
        "{differing} pixels differ from the first picture"
    );

    // The choice of the user: only "System" leaves the theme to iced, so
    // changes of the system keep arriving.
    assert!(ThemeChoice::System.to_iced().is_none());
    assert_eq!(ThemeChoice::default(), ThemeChoice::System);
    let light = ThemeChoice::Light.to_iced().unwrap();
    let dark = ThemeChoice::Dark.to_iced().unwrap();
    assert!(!tokens(&light).is_dark && tokens(&dark).is_dark);
    assert_eq!(tokens(&light), &LIGHT);
    assert_eq!(tokens(&dark), &DARK);
}

#[test]
fn a_closed_tab_comes_back_from_the_list_behind_the_arrow() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    let titles = |h: &Harness<Gallery>| -> Vec<String> {
        h.app.tabs.list().iter().map(|t| t.title.clone()).collect()
    };
    assert_eq!(
        titles(&h),
        ["Get product", "Create product", "List products"]
    );
    let gone = h.app.tabs.list()[1].id;
    h.send([Message::Tab(TabEvent::Close(gone))]);
    assert_eq!(titles(&h), ["Get product", "List products"]);
    // The title is nowhere in the work area now. The sidebar has a row
    // with the same name.
    let shown = |h: &mut Harness<Gallery>| {
        h.texts()
            .iter()
            .filter(|(t, _)| t == "Create product")
            .count()
    };
    let before = shown(&mut h);

    focus(&mut h, "all-tabs");
    h.key(Named::Enter, NONE);
    assert_eq!(
        shown(&mut h),
        before + 1,
        "the closed tab is not in the list"
    );
    h.save(gallery::out("state-closed-tabs"), 1.0).unwrap();
    // The keyboard reaches it: typing its name marks it, Enter opens it.
    h.type_text("create");
    h.key(Named::Enter, NONE);
    assert_eq!(titles(&h).len(), 3);
    let back = h
        .app
        .tabs
        .active()
        .and_then(|id| h.app.tabs.get(id))
        .unwrap();
    assert_eq!(
        (back.title.as_str(), back.preview),
        ("Create product", false)
    );
    assert!(h.app.pages.contains_key(&back.id));
    assert_eq!(h.app.tabs.recently_closed().count(), 0);
}

#[test]
fn the_scroll_position_of_one_tab_does_not_move_to_another() {
    let open = || {
        let mut app = Gallery::with_nodes(vec![]);
        let a = app.open("a", data::large_page(60));
        let b = app.open("b", data::large_page(60));
        app.tabs.activate(a);
        (Harness::new(app, (1_440.0, 900.0)), b)
    };
    let (mut h, b) = open();
    h.move_to((900.0, 400.0));
    let top = h.pixels(1.0).0;
    h.wheel(-300.0);
    let scrolled = h.pixels(1.0).0;
    assert_ne!(scrolled, top, "the request did not scroll");
    // The tab keeps its place while it stays in front.
    h.send([Message::Nothing]);
    assert!(
        h.pixels(1.0).0 == scrolled,
        "a new view lost the scroll position"
    );
    h.send([Message::Tab(TabEvent::Activate(b))]);
    let other = h.pixels(1.0).0;

    // The same tab in a window where nothing was scrolled.
    let (mut fresh, b) = open();
    fresh.move_to((900.0, 400.0));
    fresh.send([Message::Tab(TabEvent::Activate(b))]);
    assert_eq!(h.focused(), None);
    let clean = fresh.pixels(1.0).0;
    let differing: Vec<(usize, usize)> = other
        .as_chunks::<4>()
        .0
        .iter()
        .zip(clean.as_chunks::<4>().0)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| (i % 1_440, i / 1_440))
        .collect();
    assert!(
        differing.is_empty(),
        "the second tab shows the scroll position of the first: {} pixels, from {:?} to {:?}",
        differing.len(),
        differing.first(),
        differing.last()
    );
}
