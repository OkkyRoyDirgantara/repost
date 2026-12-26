//! Text fields: undo, tabs, input methods, variables and the table.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::focus::Move;
use api_ui_kit::model::kv::Column;
use api_ui_kit::model::tabs::TabId;
use api_ui_kit::testkit::Harness;
use api_ui_kit::widget::kv::cell_id;
use api_ui_kit::widget::tabs::TabEvent;
use gallery::{Gallery, Message, Place, data, params_owner, place_id};
use iced::advanced::InputMethod;
use iced::keyboard::{Modifiers, key::Code, key::Named};

type Window = Harness<Gallery>;

const NONE: Modifiers = Modifiers::empty();
const CMD: Modifiers = Modifiers::COMMAND;

/// Two tabs that show their fields at the same place in the window.
fn two_tabs() -> (Window, TabId, TabId) {
    let mut app = Gallery::with_nodes(vec![]);
    let a = app.open("a", data::empty_page("https://a.test/one"));
    let b = app.open("b", data::empty_page("https://b.test/two"));
    app.tabs.activate(a);
    (Harness::new(app, (1_440.0, 900.0)), a, b)
}

fn url(h: &Window, tab: TabId) -> &str {
    h.app.pages[&tab].url.value()
}

fn cursor(h: &Window, tab: TabId) -> usize {
    h.app.pages[&tab].url.edit().cursor()
}

fn focus_url(h: &mut Window, tab: TabId) {
    h.run(Gallery::focus_to(Move::To(place_id(tab, Place::Url))));
}

fn undo(h: &mut Window) {
    h.chord('z', Code::KeyZ, CMD);
}

#[test]
fn typing_undo_redo_and_app_shortcuts() {
    let (mut h, a, _) = two_tabs();
    focus_url(&mut h, a);
    h.type_text("/x");
    assert_eq!(url(&h, a), "https://a.test/one/x");
    undo(&mut h);
    assert_eq!(url(&h, a), "https://a.test/one");
    h.chord('z', Code::KeyZ, CMD | Modifiers::SHIFT);
    assert_eq!(url(&h, a), "https://a.test/one/x");
    // Cmd+B reaches the app and does not type a "b".
    h.chord('b', Code::KeyB, CMD);
    assert!(!h.app.sizes.sidebar_open);
    assert_eq!(url(&h, a), "https://a.test/one/x");
    // The field is still focused although the sidebar is gone.
    h.type_text("y");
    assert_eq!(url(&h, a), "https://a.test/one/xy");
}

#[test]
fn cursor_and_undo_stay_in_their_tab() {
    let (mut h, a, b) = two_tabs();
    focus_url(&mut h, a);
    h.type_text("ABC");
    h.key(Named::Home, NONE);
    h.key(Named::ArrowRight, NONE);
    h.key(Named::ArrowRight, NONE);
    assert_eq!(cursor(&h, a), 2);

    // Switch with a message, as a shortcut would do.
    h.send([Message::Tab(TabEvent::Activate(b))]);
    // The field of B must not inherit the focus of A ...
    assert_eq!(h.focused(), None);
    h.type_text("zzz");
    undo(&mut h);
    assert_eq!(
        (url(&h, a), url(&h, b)),
        ("https://a.test/oneABC", "https://b.test/two")
    );

    // ... and has its own cursor and its own history.
    focus_url(&mut h, b);
    assert_eq!(cursor(&h, b), "https://b.test/two".len());
    undo(&mut h);
    assert_eq!(
        (url(&h, a), url(&h, b)),
        ("https://a.test/oneABC", "https://b.test/two")
    );
    h.type_text("!");
    assert_eq!(url(&h, b), "https://b.test/two!");

    // Back in A everything is as it was left.
    h.send([Message::Tab(TabEvent::Activate(a))]);
    assert_eq!(cursor(&h, a), 2);
    focus_url(&mut h, a);
    h.type_text("_");
    assert_eq!(url(&h, a), "ht_tps://a.test/oneABC");
    undo(&mut h);
    undo(&mut h);
    assert_eq!(url(&h, a), "https://a.test/one");
    assert_eq!(url(&h, b), "https://b.test/two!");
}

#[test]
fn a_drag_and_a_preedit_do_not_continue_in_another_tab() {
    let (mut h, a, b) = two_tabs();
    let field = h.bounds(place_id(a, Place::Url)).unwrap();
    h.move_to((field.x + 20.0, field.center_y()));
    h.press();
    h.move_to((field.x + 90.0, field.center_y()));
    assert!(h.app.pages[&a].url.edit().selection().is_some());
    h.send([Message::Tab(TabEvent::Activate(b))]);
    h.move_to((field.x + 60.0, field.center_y()));
    assert_eq!(h.app.pages[&b].url.edit().selection(), None);
    h.release();

    focus_url(&mut h, b);
    h.preedit("ni", Some(0..2));
    h.send([Message::Tab(TabEvent::Activate(a))]);
    assert!(matches!(h.input_method, InputMethod::Disabled));
    focus_url(&mut h, a);
    h.commit("你");
    // The text goes to the field that has the focus, and only there.
    assert_eq!(url(&h, b), "https://b.test/two");
    assert!(url(&h, a).contains('你'));
}

#[test]
fn chinese_with_pinyin() {
    let (mut h, a, _) = two_tabs();
    focus_url(&mut h, a);
    let InputMethod::Enabled {
        cursor: before,
        preedit,
        ..
    } = h.input_method.clone()
    else {
        panic!("the input method is off in a focused field")
    };
    assert_eq!(preedit, None, "iced must not draw the unfinished text");

    // What macOS sends for "nihao" + space, with the marked part at the end.
    for (text, at) in [
        ("n", 1),
        ("ni", 2),
        ("ni h", 4),
        ("ni ha", 5),
        ("ni hao", 6),
    ] {
        h.preedit(text, Some(at..at));
        assert_eq!(
            url(&h, a),
            "https://a.test/one",
            "the value must not change yet"
        );
    }
    h.save(gallery::out("state-ime-pinyin"), 2.0).unwrap();
    let InputMethod::Enabled { cursor: during, .. } = h.input_method.clone() else {
        panic!()
    };
    assert_eq!(
        before.x, during.x,
        "candidates stay at the start of the text"
    );
    // Keys belong to the input method now: no send, no deletion.
    h.key(Named::Enter, NONE);
    h.key(Named::Backspace, NONE);
    assert!(!h.app.tabs.list()[0].sending);
    assert_eq!(url(&h, a), "https://a.test/one");

    h.commit("你好");
    assert_eq!(url(&h, a), "https://a.test/one你好");
    h.commit("世界");
    assert_eq!(url(&h, a), "https://a.test/one你好世界");
    // One undo step for each commit, never half a character.
    undo(&mut h);
    assert_eq!(url(&h, a), "https://a.test/one你好");
    h.key(Named::Backspace, NONE);
    assert_eq!(url(&h, a), "https://a.test/one你");
    h.key(Named::Enter, NONE);
    assert!(h.app.tabs.list()[0].sending);
}

#[test]
fn japanese_replaces_the_selection_and_can_be_cancelled() {
    let (mut h, a, _) = two_tabs();
    focus_url(&mut h, a);
    h.chord('a', Code::KeyA, CMD);
    // Hiragana, then conversion with a marked clause.
    h.preedit("にほんごを", Some(15..15));
    h.preedit("日本語を", Some(0..9));
    h.save(gallery::out("state-ime-japanese"), 2.0).unwrap();
    // Escape empties the unfinished text. The old value is still there.
    h.preedit("", None);
    assert_eq!(url(&h, a), "https://a.test/one");
    assert!(h.app.pages[&a].url.edit().selection().is_some());
    h.preedit("にほんご", Some(12..12));
    h.commit("日本語");
    assert_eq!(url(&h, a), "日本語");
    undo(&mut h);
    assert_eq!(url(&h, a), "https://a.test/one");
}

#[test]
fn ranges_from_the_system_that_cut_a_character_do_not_crash() {
    let (mut h, a, _) = two_tabs();
    focus_url(&mut h, a);
    // iced 0.14 slices the string with these ranges when it draws the text.
    let backwards = std::ops::Range { start: 5, end: 1 };
    for range in [Some(1..2), Some(0..4), Some(backwards), Some(99..120), None] {
        h.preedit("日本語", range);
    }
    h.preedit("👩‍👩‍👧 é", Some(4..9));
    h.commit("👩‍👩‍👧");
    h.key(Named::Backspace, NONE);
    assert_eq!(url(&h, a), "https://a.test/one");
}

#[test]
fn unfocusing_drops_the_unfinished_text() {
    let (mut h, a, _) = two_tabs();
    focus_url(&mut h, a);
    h.preedit("ni", Some(2..2));
    h.key(Named::Tab, NONE);
    // The key belongs to the input method. Only a click ends it.
    assert_eq!(h.focused(), Some(place_id(a, Place::Url)));
    h.click((700.0, 700.0));
    assert_eq!(h.focused(), None);
    assert!(matches!(h.input_method, InputMethod::Disabled));
    assert_eq!(url(&h, a), "https://a.test/one");
}

#[test]
fn mouse_selection_and_clipboard() {
    let (mut h, a, _) = two_tabs();
    let field = h.bounds(place_id(a, Place::Url)).unwrap();
    // A double click selects a word by the Unicode rules, so with its dots.
    let at = (field.x + 12.0 + 7.8 * 12.5, field.center_y());
    h.click(at);
    h.click(at);
    h.chord('c', Code::KeyC, CMD);
    assert_eq!(h.clipboard.0.as_deref(), Some("a.test"));
    h.clipboard.0 = Some("contoh é 你好 😀\n".into());
    h.chord('v', Code::KeyV, CMD);
    assert_eq!(url(&h, a), "https://contoh é 你好 😀/one");
    h.save(gallery::out("state-mixed-text"), 2.0).unwrap();
    undo(&mut h);
    assert_eq!(url(&h, a), "https://a.test/one");
}

#[test]
fn the_edit_menu_works_in_the_focused_field_once() {
    use api_ui_kit::widget::field::{EditCommand, edit_focused};
    let (mut h, a, b) = two_tabs();
    let run = |h: &mut Window, command| h.run(edit_focused(command).map(|_| Message::Nothing));
    // Nothing has the focus: nothing happens.
    run(&mut h, EditCommand::Paste);
    focus_url(&mut h, a);
    run(&mut h, EditCommand::SelectAll);
    run(&mut h, EditCommand::Cut);
    assert_eq!(
        (url(&h, a), h.clipboard.0.as_deref()),
        ("", Some("https://a.test/one"))
    );
    run(&mut h, EditCommand::Paste);
    run(&mut h, EditCommand::Paste);
    assert_eq!(url(&h, a), "https://a.test/onehttps://a.test/one");
    run(&mut h, EditCommand::Undo);
    assert_eq!(url(&h, a), "https://a.test/one");
    run(&mut h, EditCommand::Undo);
    run(&mut h, EditCommand::Undo);
    run(&mut h, EditCommand::Undo);
    assert_eq!(url(&h, a), "https://a.test/one");
    run(&mut h, EditCommand::Redo);
    assert_eq!(url(&h, a), "");
    assert_eq!(url(&h, b), "https://b.test/two");
}

#[test]
fn variables_open_a_popup_at_their_place() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    let tab = h.app.tabs.active().unwrap();
    let field = h.bounds(place_id(tab, Place::Url)).unwrap();
    let (x, y) = (field.x + 12.0, field.center_y());
    h.move_to((x + 30.0, y));
    let popup = h.app.popup.clone().expect("a popup for the variable");
    assert_eq!(popup.token.range, 0..11);
    h.save(gallery::out("state-variable-popup"), 2.0).unwrap();
    // Moving into the popup keeps it open, and its field can be edited.
    let value = h.bounds("variable-value").unwrap();
    assert!(
        (value.x - 12.0 - 1.0 - x).abs() <= 1.0,
        "popup at {} for a variable at {x}",
        value.x - 13.0
    );
    assert!(value.y > field.y + field.height);
    h.move_to(value.center());
    h.click(value.center());
    h.key(Named::End, NONE);
    h.type_text("/v2");
    assert_eq!(h.app.vars[0].1.value(), "https://staging.example.com/v2");
    h.key(Named::Escape, NONE);
    assert!(h.app.popup.is_none());

    // Keyboard: the cursor in the variable, then Alt+Enter.
    h.run(Gallery::focus_to(Move::To(place_id(tab, Place::Url))));
    h.key(Named::Home, NONE);
    h.key(Named::ArrowRight, NONE);
    h.key(Named::Enter, Modifiers::ALT);
    assert!(h.app.popup.as_ref().unwrap().pinned);
    assert_eq!(h.focused(), Some("variable-value".into()));
    h.key(Named::Tab, NONE);
    assert_eq!(
        h.focused(),
        Some("variable-value".into()),
        "Tab stays in the popup"
    );
    h.key(Named::Escape, NONE);
    assert_eq!(h.focused(), Some(place_id(tab, Place::Url)));
}

#[test]
fn autocomplete_inserts_a_variable_as_one_step() {
    let (mut h, a, _) = two_tabs();
    focus_url(&mut h, a);
    h.type_text("/{{ba");
    h.save(gallery::out("state-autocomplete"), 2.0).unwrap();
    h.key(Named::ArrowDown, NONE);
    h.key(Named::Enter, NONE);
    assert_eq!(url(&h, a), "https://a.test/one/{{basePath}}");
    assert!(
        !h.app.tabs.list()[0].sending,
        "Enter must not send while the list is open"
    );
    undo(&mut h);
    assert_eq!(url(&h, a), "https://a.test/one/{{ba");
    // Escape closes the list and leaves the text alone.
    h.key(Named::Backspace, NONE);
    h.key(Named::Escape, NONE);
    h.key(Named::Enter, NONE);
    assert!(h.app.tabs.list()[0].sending);
    assert_eq!(url(&h, a), "https://a.test/one/{{b");
}

#[test]
fn table_keys_and_undo() {
    let mut h = Harness::new(Gallery::mockup(), (1_440.0, 900.0));
    let tab = h.app.tabs.active().unwrap();
    let owner = params_owner(tab);
    let cell = |h: &Window, row, column| cell_id(owner, h.app.cell(tab, row, column).unwrap());
    let rows = |h: &Window| h.app.pages[&tab].params.rows().len();
    let first = cell(&h, 0, Column::Value);
    let second = cell(&h, 1, Column::Value);

    h.run(Gallery::focus_to(Move::To(first.clone())));
    h.type_text("é");
    h.key(Named::Enter, NONE);
    assert_eq!(h.focused(), Some(second.clone()));
    assert_eq!(rows(&h), 4);
    // Move the row up, delete it, and undo. The focus follows.
    h.key(Named::ArrowUp, Modifiers::ALT);
    assert_eq!(h.app.pages[&tab].params.rows()[0].key.value(), "currency");
    assert_eq!(
        h.focused(),
        Some(second.clone()),
        "the focus moves with the row"
    );
    h.key(Named::Backspace, CMD | Modifiers::SHIFT);
    assert_eq!((rows(&h), h.focused()), (3, Some(first.clone())));
    undo(&mut h);
    assert_eq!((rows(&h), h.focused()), (4, Some(second)));
    undo(&mut h);
    undo(&mut h);
    assert_eq!(h.app.pages[&tab].params.rows()[0].value.value(), "stock");
    // Typing in the last row adds a new one and keeps the focus.
    let last = cell(&h, 3, Column::Key);
    h.run(Gallery::focus_to(Move::To(last.clone())));
    h.type_text("page");
    assert_eq!((rows(&h), h.focused()), (5, Some(last)));
}
