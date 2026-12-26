//! A table with notes and buttons in its cells, as the variables use it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use api_ui_kit::model::kv::{Cell, Column, KvAction, KvTable, RowId};
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::button::icon_button;
use api_ui_kit::widget::dropdown::dropdown;
use api_ui_kit::widget::field::VarStatus;
use api_ui_kit::widget::kv::{Extras, cell_id, kv_table};
use api_ui_kit::widget::label::label;
use api_ui_kit::widget::menu::action;
use api_ui_kit::{icon, widget::button::plain};
use iced::advanced::widget::Id;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::{Element, Point, Task};

#[derive(Debug, Clone)]
#[allow(dead_code, reason = "the fields are read in the debug output")]
enum Message {
    Table(KvAction),
    Secret(RowId),
    Share(RowId),
    Restore,
    Columns,
    Menu(Cell, Point),
}

struct Page {
    table: KvTable,
    active: Option<RowId>,
    description: bool,
    fourth: bool,
    heard: Vec<String>,
}

impl App for Page {
    type Message = Message;

    fn view(&self) -> Element<'_, Message> {
        let menu = dropdown(
            icon_button(icon::ELLIPSIS, 14.0, false).id("columns"),
            vec![action("Description", "", Message::Columns)],
        );
        let mut table = kv_table(1, &self.table, |_| VarStatus::Unknown, Message::Table)
            .titles(["Variable", "Value", "Description"])
            .description(self.description)
            .head_end(menu)
            .on_context(Message::Menu)
            .extras(self.active, |row| Extras {
                key_note: Some(label("Secret").into()),
                key_tools: Some(
                    plain("Lock")
                        .id("lock")
                        .on_press(Message::Secret(row.id))
                        .into(),
                ),
                value_note: Some(label("Shared").into()),
                value_tools: Some(
                    plain("Share")
                        .id(format!("share-{}", row.id))
                        .on_press(Message::Share(row.id))
                        .into(),
                ),
                instead_of_value: (row.key.value() == "gone").then(|| {
                    plain("Restore")
                        .id("restore")
                        .on_press(Message::Restore)
                        .into()
                }),
                secure: row.key.value() == "token",
                placeholder: "not set",
            });
        if self.fourth {
            table = table.fourth("Shared value", |_| label("same").into());
        }
        table.into()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Table(action) => {
                self.table.perform(action, Instant::now());
            }
            other => self.heard.push(format!("{other:?}")),
        }
        Task::none()
    }
}

fn row(key: &str, value: &str) -> (bool, String, String, String) {
    (true, key.to_owned(), value.to_owned(), "about".to_owned())
}

fn page() -> Harness<Page> {
    let table = KvTable::new([row("base", "http"), row("token", "geheim"), row("gone", "")]);
    let page = Page {
        table,
        active: None,
        description: false,
        fourth: false,
        heard: Vec::new(),
    };
    Harness::new(page, (700.0, 300.0))
}

fn id(page: &Harness<Page>, row: usize, column: Column) -> Id {
    let row = page.app.table.rows()[row].id;
    cell_id(1, Cell { row, column })
}

#[test]
fn a_row_shows_its_notes_until_the_mouse_is_in_it() {
    let mut page = page();
    assert_eq!(
        page.texts().iter().filter(|(t, _)| t == "Shared").count(),
        3
    );
    assert!(!page.shows("Share"));
    let first = page.bounds(id(&page, 0, Column::Value)).unwrap();
    page.move_to(first.center());
    // One note went, and the buttons stand in its place.
    assert_eq!(
        page.texts().iter().filter(|(t, _)| t == "Shared").count(),
        2
    );
    let share = page.text_bounds("Share").unwrap();
    page.click(share.center());
    let lock = page.text_bounds("Lock").unwrap();
    page.click(lock.center());
    assert_eq!(page.app.heard, ["Share(1)", "Secret(1)"]);
    // The empty last row has neither.
    let last = page.bounds(id(&page, 3, Column::Value)).unwrap();
    page.move_to(last.center());
    assert!(!page.shows("Share"));
}

#[test]
fn the_text_never_runs_below_what_stands_at_its_end() {
    let mut page = page();
    let note = page.text_bounds("Shared").unwrap();
    let first = id(&page, 0, Column::Value);
    let text = page.bounds(first).unwrap();
    assert!(text.x + text.width <= note.x);
    let last = page.bounds(id(&page, 3, Column::Value)).unwrap();
    assert!(last.width > text.width);
}

#[test]
fn the_keyboard_reaches_the_buttons_of_its_row() {
    let mut page = page();
    let first = page.app.table.rows()[0].id;
    let ids = |page: &mut Harness<Page>| -> Vec<Option<Id>> {
        page.focusables().into_iter().map(|(id, ..)| id).collect()
    };
    assert!(!ids(&mut page).contains(&Some(Id::from("share-1"))));
    page.app.active = Some(first);
    page.send([]);
    page.advance(std::time::Duration::from_millis(1));
    let order = ids(&mut page);
    let at = |wanted: Id| {
        order
            .iter()
            .position(|id| *id == Some(wanted.clone()))
            .unwrap()
    };
    let (key, value) = (id(&page, 0, Column::Key), id(&page, 0, Column::Value));
    assert!(at(key) < at(Id::from("lock")));
    assert!(at(Id::from("lock")) < at(value.clone()));
    assert_eq!(at(value) + 1, at(Id::from("share-1")));
}

#[test]
fn columns_come_and_go_and_a_narrow_table_has_two() {
    let mut page = page();
    assert!(!page.shows("Description"));
    assert!(page.shows("Variable"));
    page.app.description = true;
    page.app.fourth = true;
    page.resize((701.0, 300.0));
    assert!(page.shows("same"));
    let about = page.bounds(id(&page, 0, Column::Description)).unwrap();
    let same = page.text_bounds("same").unwrap();
    assert!(about.width > 60.0 && about.x + about.width <= same.x);
    page.resize((400.0, 300.0));
    assert!(!page.shows("same"));
    assert!(page.bounds(id(&page, 0, Column::Description)).is_none());
}

#[test]
fn the_menu_of_the_title_opens_and_something_else_can_stand_for_a_value() {
    let mut page = page();
    let menu = page.bounds("columns").unwrap();
    page.click(menu.center());
    let entry = page.text_bounds("Description").unwrap();
    page.click(entry.center());
    let restore = page.text_bounds("Restore").unwrap();
    page.click(restore.center());
    assert_eq!(page.app.heard, ["Columns", "Restore"]);
    assert!(page.bounds(id(&page, 2, Column::Value)).is_none());
}

#[test]
fn a_right_click_selects_the_place_first_and_keeps_a_selection() {
    let mut page = page();
    let first = page.bounds(id(&page, 0, Column::Value)).unwrap();
    page.secondary_click(Point::new(first.x + 14.0, first.center_y()));
    assert_eq!(page.app.heard.len(), 1);
    assert!(page.app.heard[0].starts_with("Menu(Cell { row: 1, column: Value }"));
    assert_eq!(page.focused(), Some(id(&page, 0, Column::Value)));
    let cell = Cell {
        row: 1,
        column: Column::Value,
    };
    assert!(page.app.table.edit(cell).unwrap().selection().is_none());
    page.click(Point::new(first.x + 14.0, first.center_y()));
    page.key(Named::End, Modifiers::empty());
    page.key(Named::Home, Modifiers::SHIFT);
    assert_eq!(
        page.app.table.edit(cell).unwrap().selected_text(),
        Some("http")
    );
    page.secondary_click(Point::new(first.x + 14.0, first.center_y()));
    assert_eq!(
        page.app.table.edit(cell).unwrap().selected_text(),
        Some("http")
    );
}

#[test]
fn the_focus_stays_when_the_columns_change() {
    let mut page = page();
    let first = id(&page, 0, Column::Value);
    let at = page.bounds(first.clone()).unwrap().center();
    page.click(at);
    page.app.description = true;
    page.resize((690.0, 300.0));
    assert_eq!(page.focused(), Some(first));
}
