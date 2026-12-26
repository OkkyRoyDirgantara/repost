//! Looks that no picture of the gallery shows: long names in menus and in the titles of
//! dialogs, and the names before a field that renames.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use api_ui_kit::layout::{Fill, boxed, column, row};
use api_ui_kit::model::text::Field;
use api_ui_kit::testkit::{App, Harness};
use api_ui_kit::widget::dialog::dialog;
use api_ui_kit::widget::field::text_field;
use api_ui_kit::widget::menu::{MenuItem, action, heading, menu};
use api_ui_kit::widget::overflow::{breadcrumb, breadcrumb_before};
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use iced::{Element, Task};

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Chosen(u8),
    Close,
}

/// A list of entries, and what was chosen from it.
struct List {
    items: Vec<MenuItem<Msg>>,
    chosen: Vec<Msg>,
}

impl App for List {
    type Message = Msg;

    fn view(&self) -> Element<'_, Msg> {
        menu(self.items.clone(), Msg::Close).width(240.0).into()
    }

    fn update(&mut self, message: Msg) -> Task<Msg> {
        self.chosen.push(message);
        Task::none()
    }
}

fn list(items: Vec<MenuItem<Msg>>) -> Harness<List> {
    let chosen = Vec::new();
    Harness::new(List { items, chosen }, (240.0, 160.0))
}

fn pixels(name: &str, hint: &str) -> Vec<u8> {
    list(vec![action(name, hint, Msg::Chosen(1))]).pixels(1.0).0
}

#[test]
fn a_name_that_is_too_long_for_a_menu_ends_in_an_ellipsis() {
    let long = "Internal reporting service of the finance department";
    let shown = pixels(long, "");
    let cut = (1..long.len()).find(|end| pixels(&format!("{}…", &long[..*end]), "") == shown);
    assert!(cut.is_some_and(|end| end > 20), "{cut:?}");
    // A name and a hint that do not fit share the row: both can be read, none is dropped.
    let hint = "OPTIONS · Internal reporting service";
    let both = pixels(long, hint);
    let same = (1..long.len()).any(|end| {
        (1..hint.len())
            .filter(|at| hint.is_char_boundary(*at))
            .any(|at| pixels(&format!("{}…", &long[..end]), &format!("{}…", &hint[..at])) == both)
    });
    assert!(same);
}

#[test]
fn a_heading_is_shown_and_never_chosen() {
    let mut h = list(vec![
        heading("Recent"),
        action("First", "", Msg::Chosen(1)),
        heading("Items"),
        action("Second", "", Msg::Chosen(2)),
    ]);
    assert!(h.shows("Recent") && h.shows("Items"));
    let at = h.text_bounds("Items").unwrap().center();
    h.click(at);
    assert!(h.app.chosen.is_empty());
    for _ in 0..2 {
        h.key(Named::ArrowDown, Modifiers::empty());
    }
    h.key(Named::Enter, Modifiers::empty());
    assert_eq!(h.app.chosen, [Msg::Chosen(2)]);
}

struct Question(String);

impl App for Question {
    type Message = Msg;

    fn view(&self) -> Element<'_, Msg> {
        column![dialog(self.0.as_str(), Msg::Close).width(300.0)].into()
    }

    fn update(&mut self, _: Msg) -> Task<Msg> {
        Task::none()
    }
}

#[test]
fn a_long_title_of_a_dialog_goes_on_in_the_next_line() {
    let height = |title: &str| {
        let mut h = Harness::new(Question(title.to_owned()), (400.0, 300.0));
        h.text_bounds(title).unwrap().height
    };
    let one = height("Save changes?");
    let title = "Save changes to \"Download the yearly summary as a spreadsheet\"?";
    assert!(
        height(title) >= 2.0 * one,
        "the end of the question is lost"
    );
}

struct Crumbs(Option<Field>);

impl App for Crumbs {
    type Message = Msg;

    fn view(&self) -> Element<'_, Msg> {
        let above = ["Toko API", "Products"];
        match &self.0 {
            None => breadcrumb("crumb", &[above[0], above[1], "Get product"], |_| {
                Msg::Close
            }),
            Some(name) => boxed(row![
                breadcrumb_before(&above),
                text_field("name", name.edit()).id("name").width(200)
            ])
            .width(Fill)
            .into(),
        }
    }

    fn update(&mut self, _: Msg) -> Task<Msg> {
        Task::none()
    }
}

#[test]
fn the_names_stay_in_place_when_the_last_one_becomes_a_field() {
    let size = (700.0, 40.0);
    let mut shown = Harness::new(Crumbs(None), size);
    let mut typed = Harness::new(Crumbs(Some(Field::new("Get product"))), size);
    for name in ["Toko API", "Products"] {
        let (a, b) = (
            shown.text_bounds(name).unwrap(),
            typed.text_bounds(name).unwrap(),
        );
        assert!((a.x - b.x).abs() < 0.6, "{name}: {a:?} {b:?}");
    }
    let button = shown.bounds("crumb-2").unwrap();
    let field = typed.bounds("name").unwrap();
    assert!((button.x - field.x).abs() < 0.6, "{button:?} {field:?}");
}
